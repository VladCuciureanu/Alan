//! Front desks: how this device gets to know one, what their owners do there, and rooms from a backup code.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use alan_core::{
    Id, Refused, Secret,
    addresses::home,
    code::{Code, InviteCode, PassCode},
    desk::{Desk, new_owner_proof, pass_proof, restore_proof},
    documents::{MAX_USES, Registry},
    envelope::Envelope,
    rooms::Rooms,
    text::check_display_name,
    words::words,
};
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::sleep;

use crate::{
    book::Book,
    commands::{Answer, bad},
    control::{DeskError, Line, Rights, Shown},
    daemon::{Daemon, Failure},
    node::is_label,
    store::{Note, Settings},
    sync::{Keeper, TRIES},
    util::{fill, new_secret, random_ms, unix_now},
    vault::{RegistryChange, Terms},
};

const DAY: u64 = 24 * 3600;
const MAX_DAYS: u32 = 30;

/// The answer that says nothing but no.
fn is_no(e: &DeskError) -> bool {
    matches!(e, DeskError::Refused { code, .. } if code == "not_allowed")
}

/// In place of that answer, one that says what was refused.
fn instead(code: &str, message: &str) -> impl Fn(DeskError) -> Failure {
    let failure = Failure::new(code, message);
    move |e| if is_no(&e) { failure.clone() } else { e.into() }
}

impl Daemon {
    /// Says what a code is, without contacting anybody.
    pub(crate) fn read_code(&self, text: &str) -> Answer {
        let keeper = self.keeper()?;
        let code = Code::parse(text)?;
        let desk = code.desk();
        keeper.check_code(desk)?;
        let (kind, name) = match &code {
            Code::Invite(_) => ("invite", None),
            Code::Pass(pass) => ("pass", Some(&pass.name)),
            Code::Setup { .. } => ("setup", None),
            Code::RoomBackup { .. } => ("room_backup", None),
            Code::OwnerBackup { .. } => ("owner_backup", None),
        };
        let mut found = json!({
            "kind": kind, "address": desk.address, "words": words(&desk.id),
            "known": keeper.book.desks().contains(desk),
        });
        if let Some(name) = name {
            found["name"] = name.as_str().into();
        }
        Ok(found)
    }

    pub(crate) async fn add_desk(&self, code: &str) -> Answer {
        let keeper = self.keeper()?;
        let code = Code::parse(code)?;
        keeper.check_code(code.desk())?;
        let line = keeper.line(code.desk())?;
        let _one = line.changing.lock().await;
        let backup = match &code {
            Code::Pass(pass) => keeper.come_with(&line, pass).await.map(|()| None)?,
            Code::Setup { key, .. } => keeper.set_up(&line, key).await?,
            Code::OwnerBackup { key, .. } => keeper.come_as_owner(&line, key).await.map(|()| None)?,
            _ => return Err(bad("this code is for a room")),
        };
        let mut answer = json!({"desk": line.desk.id});
        if let Some(backup) = backup {
            answer["backup"] = backup.into();
        }
        Ok(answer)
    }

    pub(crate) async fn forget_desk(&self, desk: &Id) -> Answer<()> {
        let keeper = self.keeper()?;
        let book = &keeper.book;
        let line = keeper.known_desk(desk)?;
        let has_rooms = || Failure::new("has_rooms", "this device is still in rooms of this front desk");
        if !book.rooms_at(desk).is_empty() {
            return Err(has_rooms());
        }
        let _one = line.changing.lock().await;
        if book.settings().owned.contains(desk) {
            match newest_registry(&line).await {
                Ok(known) => {
                    let known = known.and_then(|doc| doc.open_as::<Registry>().ok());
                    let is_another = |r: &Registry| {
                        let mut others = r.owners.iter().filter(|id| **id != book.me);
                        others.any(|id| !r.banned.contains(id))
                    };
                    if !known.is_some_and(|r| is_another(r.content())) {
                        let text = "without this device, the front desk would have no owner";
                        return Err(Failure::new("only_owner", text));
                    }
                }
                // Somebody else is at its address, or it has blocked this device: there is nothing left to own.
                Err(DeskError::Changed) => {}
                Err(e) if is_no(&e) => {}
                Err(e) => return Err(e.into()),
            }
        }
        if !book.forget_desk(&line.desk)? {
            return Err(has_rooms());
        }
        book.vault.delete_owner_key(desk)?;
        line.close().await;
        Ok(())
    }

    pub(crate) fn backup_kept(&self, desk: &Id) -> Answer<()> {
        Ok(self.keeper()?.book.vault.backup_kept(desk)?)
    }

    pub(crate) async fn make_pass(
        &self,
        desk: &Id,
        name: &str,
        (uses, days): (u32, u32),
        create: bool,
        note: String,
    ) -> Answer {
        let keeper = self.keeper()?;
        check_display_name(name)?;
        if !is_label(&note) {
            return Err(bad("the note is too long, or has signs that cannot be seen"));
        }
        if !(1..=MAX_USES).contains(&uses.into()) || !(1..=MAX_DAYS).contains(&days) {
            return Err(bad("a pass is for 1 to 50 devices and 1 to 30 days"));
        }
        let line = keeper.owned_desk(desk)?;
        let key = new_secret();
        let terms = Terms {
            pass: key.id(),
            uses: uses.into(),
            expires: unix_now() + u64::from(days) * DAY,
            create,
        };
        let pass = keeper.book.vault.sign_pass(desk, &terms)?;
        line.ask::<Value>("set_pass", json!({"doc": pass})).await?;
        let note = Note {
            desk: *desk,
            text: note,
            expires: terms.expires,
        };
        keeper.book.change_settings(|s| {
            // The front desk has forgotten those by then.
            s.notes.retain(|_, n| n.expires + 30 * DAY > unix_now());
            s.notes.insert(terms.pass, note);
        })?;
        let (name, desk) = (name.into(), line.desk.clone());
        let link = Code::Pass(PassCode { key, name, desk }).link();
        Ok(json!({"pass": terms.pass, "link": link}))
    }

    pub(crate) async fn close_pass(&self, desk: &Id, pass: &Id) -> Answer<()> {
        let keeper = self.keeper()?;
        let line = keeper.owned_desk(desk)?;
        line.ask::<Value>("close_pass", json!({"pass": pass})).await?;
        Ok(keeper.book.change_settings(|s| {
            s.notes.remove(pass);
        })?)
    }

    pub(crate) async fn passes(&self, desk: &Id) -> Answer {
        #[derive(Deserialize)]
        struct Passes {
            passes: Vec<OnePass>,
        }
        let keeper = self.keeper()?;
        let line = keeper.owned_desk(desk)?;
        let Passes { mut passes } = line.ask("passes", json!({})).await?;
        keeper.book.add_notes(desk, &mut passes);
        Ok(json!({"passes": passes}))
    }

    /// Has the next registry of a front desk signed, on top of the newest one, and publishes it.
    pub async fn change_registry(&self, desk: &Id, change: &RegistryChange) -> Answer<()> {
        let keeper = self.keeper()?;
        let line = keeper.owned_desk(desk)?;
        // Nobody could undo it here.
        if matches!(change, RegistryChange::Ban { device, banned: true } if *device == keeper.book.me) {
            return Err(Refused::Protected.into());
        }
        let _one = line.changing.lock().await;
        keeper.publish_registry(&line, change).await
    }

    /// The front desk knows only ids. Names are those that this device can read in its own rooms.
    pub(crate) async fn overview(&self, desk: &Id) -> Answer {
        #[derive(Deserialize)]
        struct Overview {
            rooms: Vec<OneRoom>,
            devices: Vec<OneDevice>,
            registry: Option<Envelope>,
            passes: Vec<OnePass>,
        }
        #[derive(Deserialize)]
        struct OneRoom {
            id: Id,
            created_by: Id,
            members: Vec<Id>,
            joins: Vec<Id>,
            online: Vec<Id>,
        }
        #[derive(Deserialize)]
        struct OneDevice {
            id: Id,
            seen: u64,
            version: Option<String>,
            online: bool,
            create: bool,
        }
        let keeper = self.keeper()?;
        let line = keeper.owned_desk(desk)?;
        let mut all: Overview = line.ask("overview", json!({})).await?;
        keeper.book.add_notes(desk, &mut all.passes);
        let known = all.registry.and_then(|doc| doc.open_as::<Registry>().ok());
        let known = known.as_ref().map(|r| r.content());
        let here = keeper.book.snapshot();
        let names: BTreeMap<Id, String> = here
            .rooms()
            .flat_map(|r| here.members(r))
            .map(|m| (m.id, m.name))
            .collect();
        let rooms = all.rooms.iter().map(|r| {
            let name = here.room(&r.id).map(|r| here.name_of(r));
            let members: BTreeSet<&Id> = r.members.iter().chain(&r.joins).collect();
            json!({"id": r.id, "name": name, "created_by": r.created_by, "members": members.len(), "online": r.online.len()})
        });
        let devices = all.devices.iter().map(|d| {
            // The text of another computer.
            let version = d
                .version
                .iter()
                .flat_map(|v| v.chars())
                .filter(|c| !c.is_control());
            json!({
                "id": d.id, "name": names.get(&d.id), "ip": home(&d.id), "last_seen": d.seen, "online": d.online,
                "version": version.take(32).collect::<String>(), "creator": d.create,
                "banned": known.is_some_and(|r| r.banned.contains(&d.id)),
            })
        });
        let (rooms, devices): (Vec<_>, Vec<_>) = (rooms.collect(), devices.collect());
        Ok(json!({"rooms": rooms, "devices": devices, "passes": all.passes}))
    }

    /// Puts this device back into a room, with the key of the room from its backup code.
    pub(crate) async fn restore_room(&self, code: &str) -> Answer<Id> {
        #[derive(Deserialize)]
        struct All {
            docs: Vec<Envelope>,
        }
        let keeper = self.keeper()?;
        let book = &keeper.book;
        let Code::RoomBackup { key, desk } = Code::parse(code)? else {
            return Err(bad("this is not the backup code of a room"));
        };
        let room = key.id();
        if book.with_room(&room, |_, r| *r.desk() != desk) == Some(true) {
            return Err(Refused::OtherDesk.into());
        }
        keeper.check_code(&desk)?;
        let line = keeper.line(&desk)?;
        let _one = line.changing.lock().await;
        // Whoever has the key of a room comes as if invited by it.
        let invite = InviteCode {
            room,
            key: key.clone(),
            desk: desk.clone(),
        };
        let rights = keeper.connect(&line, Shown::Invite(&invite)).await?.rights;
        let mut result = Err(DeskError::Conflict(None));
        for _ in 0..TRIES {
            let asked = json!({"room": room, "proof": restore_proof(&key, &book.me)});
            let All { docs } = line.ask("restore", asked).await?;
            let mut rooms = book.snapshot();
            take_room(&mut rooms, &key, &desk, &docs)?;
            let made = back_in(&mut rooms, &key, book.device(), &book.settings(), rights.create)?;
            result = publish(&line, &made).await;
            match &result {
                Err(DeskError::Conflict(_)) => sleep(random_ms(50, 500)).await,
                Err(_) => break,
                Ok(()) => {
                    // The key first: a room without it could not be changed from here.
                    book.vault.restore_room_key(&key)?;
                    let all = [docs, made].concat();
                    book.update(|rooms| take_room(rooms, &key, &desk, &all))?;
                    book.set_closed(&desk.id, room, false);
                    return Ok(room);
                }
            }
        }
        result?;
        Ok(room)
    }
}

/// Everything about a room that its key can read.
fn take_room(rooms: &mut Rooms, key: &Secret, desk: &Desk, docs: &[Envelope]) -> alan_core::Result<()> {
    let id = key.id();
    rooms.add_room(id, desk.clone())?;
    for doc in docs {
        let base = matches!(doc.kind.as_str(), "room" | "rules" | "members");
        match rooms.accept_confirmed(doc, unix_now()) {
            // Of the invites and joins of others, some may not count any more.
            Err(e) if base && e != Refused::Older => return Err(e),
            _ => {}
        }
    }
    let list = rooms.room(&id).and_then(|r| r.member_list());
    let list = list.ok_or(Refused::MissingRules)?;
    if let Some(secret) = key.unlock(&list.room, &list.secret, &list.room_lock) {
        rooms.know_secret(secret)?;
    }
    Ok(())
}

/// What makes this device a member again, and the one in the place of the room's creator if it may create rooms.
fn back_in(
    rooms: &mut Rooms,
    key: &Secret,
    device: &Secret,
    settings: &Settings,
    as_creator: bool,
) -> alan_core::Result<Vec<Envelope>> {
    let (id, me, now) = (key.id(), rooms.me(), unix_now());
    let mut made = Vec::new();
    let list = |rooms: &Rooms| rooms.room(&id).and_then(|r| r.member_list().cloned());
    let mut take = |rooms: &mut Rooms, doc: Envelope| {
        rooms.accept(&doc, now)?;
        made.push(doc);
        alan_core::Result::Ok(())
    };
    if list(rooms).is_some_and(|l| l.removed.contains(&me)) {
        let doc = rooms.readmit(&id, key, &me, now, &mut fill)?;
        take(rooms, doc)?;
    }
    if list(rooms).is_some_and(|l| l.get(&me).is_none()) {
        // An invite for itself, which nobody else gets to see.
        let (invite, code) = rooms.invite(&id, key, new_secret(), "", 3600, now, &mut fill)?;
        rooms.accept(&invite, now)?;
        let (join, _) = code.join(&invite, device, &settings.name, settings.machine, &mut fill)?;
        rooms.accept(&join, now)?;
        let doc = rooms
            .merge_joins(&id, key, now, &mut fill)?
            .ok_or(Refused::NotAMember)?;
        take(rooms, doc)?;
    }
    if as_creator && rooms.room(&id).and_then(|r| r.created_by()) != Some(me) {
        let doc = rooms.change_creator(key, me, now)?;
        take(rooms, doc)?;
    }
    Ok(made)
}

async fn publish(line: &Line, documents: &[Envelope]) -> Result<(), DeskError> {
    for document in documents {
        line.ask::<Value>("put", json!({"doc": document})).await?;
    }
    Ok(())
}

/// As the front desk lists it, and the note that only this device has.
#[derive(Deserialize, Serialize)]
struct OnePass {
    pass: Id,
    uses: u64,
    used: u64,
    expires: u64,
    create: bool,
    #[serde(skip_deserializing)]
    note: String,
}

impl Book {
    fn add_notes(&self, desk: &Id, passes: &mut [OnePass]) {
        let notes = self.settings().notes;
        for pass in passes {
            let note = notes.get(&pass.pass).filter(|n| n.desk == *desk);
            pass.note = note.map(|n| n.text.clone()).unwrap_or_default();
        }
    }
}

/// Who may do what at this front desk. For its owner only.
async fn newest_registry(line: &Line) -> Result<Option<Envelope>, DeskError> {
    #[derive(Deserialize)]
    struct Stored {
        doc: Option<Envelope>,
    }
    Ok(line.ask::<Stored>("registry", json!({})).await?.doc)
}

impl Keeper {
    /// Whether to do anything with a code for this front desk. With the key of one that is known here, but another
    /// address, somebody would stand between the two: its words would even be the right ones.
    pub(crate) fn check_code(&self, desk: &Desk) -> Answer<()> {
        self.check(desk)?;
        let moved = |known: &Desk| known.id == desk.id && known.address != desk.address;
        if self.book.desks().iter().any(moved) {
            let text = "this front desk is known here under another address";
            return Err(Failure::new("other_address", text));
        }
        Ok(())
    }

    fn known_desk(&self, id: &Id) -> Answer<Arc<Line>> {
        let desk = self.book.desks().into_iter().find(|d| d.id == *id);
        let desk = desk.ok_or(Failure::new("not_found", "this front desk is not here"))?;
        Ok(self.line(&desk)?)
    }

    fn owned_desk(&self, id: &Id) -> Answer<Arc<Line>> {
        let line = self.known_desk(id)?;
        let here = self.book.vault.has_owner_key(id)?;
        here.then_some(line).ok_or(Failure::new(
            "not_allowed",
            "the owner key of this front desk is not on this device",
        ))
    }

    async fn come_with(&self, line: &Line, code: &PassCode) -> Answer<()> {
        let refused = || instead("not_let_in", "the front desk does not take this pass");
        let was_here = self.book.desks().contains(&line.desk);
        // One that is here already gets another name only if the pass is good.
        let name = Some(code.name.as_str());
        let first = name.filter(|_| !was_here);
        let shown = Shown::Pass(&code.key);
        self.connect_as(line, shown, first).await.map_err(refused())?;
        // If the front desk knew this device already, it has not looked at the pass.
        let proof = pass_proof(&code.key, &line.desk.id, &self.book.me);
        let asked = json!({"pass": code.key.id(), "proof": proof});
        if let Err(e) = line.ask::<Value>("use_pass", asked).await {
            if !was_here && is_no(&e) {
                self.book.forget_desk(&line.desk)?;
            }
            return Err(refused()(e));
        }
        Ok(self.book.registered_as(&line.desk, name)?)
    }

    /// Answers with the backup code of the new owner key. If an earlier answer did not reach the user, the same link
    /// brings it again; another link says nothing of it.
    async fn set_up(&self, line: &Line, setup: &Secret) -> Answer<Option<String>> {
        let over = || {
            Failure::new(
                "setup_over",
                "this front desk has an owner, or the link is too old",
            )
        };
        let (vault, desk) = (&self.book.vault, &line.desk);
        if self.book.settings().owned.contains(&desk.id) {
            return vault.backup_again(desk, setup)?.map(Some).ok_or_else(over);
        }
        if self.finish(line).await? {
            return Ok(vault.backup_again(desk, setup)?);
        }
        let refused = |e: DeskError| if is_no(&e) { over() } else { e.into() };
        line.connect(Shown::Setup(setup)).await.map_err(refused)?;
        let (owner, backup) = vault.create_owner_key(desk, &setup.id())?;
        let registry = vault.sign_registry(&desk.id, &RegistryChange::Join, None)?;
        let proof = new_owner_proof(setup, &desk.id, &owner);
        let asked = json!({"owner": owner, "proof": proof, "registry": registry});
        match line.ask::<Rights>("setup", asked).await {
            Ok(rights) => {
                line.has_rights(&rights);
                self.now_owns(line)?;
                Ok(Some(backup))
            }
            Err(e) => {
                if matches!(e, DeskError::Refused { .. }) {
                    vault.delete_owner_key(&desk.id)?;
                    line.close().await;
                }
                // Else it may have been done, and the next attempt finds out.
                Err(refused(e))
            }
        }
    }

    /// An earlier attempt to set up may have reached the front desk although its answer got lost. If not, its key is
    /// worth nothing.
    async fn finish(&self, line: &Line) -> Answer<bool> {
        let (vault, desk) = (&self.book.vault, &line.desk.id);
        if self.book.settings().owned.contains(desk) || !vault.has_owner_key(desk)? {
            return Ok(false);
        }
        let proof = vault.owner_proof(desk)?;
        match line.connect(Shown::Owner(&proof)).await {
            Ok(_) => {}
            Err(e) if is_no(&e) => {
                vault.delete_owner_key(desk)?;
                return Ok(false);
            }
            Err(e) => return Err(e.into()),
        }
        self.join_owners(line).await?;
        Ok(true)
    }

    async fn come_as_owner(&self, line: &Line, key: &Secret) -> Answer<()> {
        let (vault, desk) = (&self.book.vault, &line.desk.id);
        self.finish(line).await?;
        let is_new = vault.restore_owner_key(desk, key)?;
        let come = async {
            let proof = vault.owner_proof(desk)?;
            line.connect(Shown::Owner(&proof)).await?;
            self.join_owners(line).await
        };
        let result = come.await;
        if result.is_err() && is_new {
            vault.delete_owner_key(desk)?;
        }
        result
    }

    /// Over a connection that was opened with the owner key.
    async fn join_owners(&self, line: &Line) -> Answer<()> {
        self.publish_registry(line, &RegistryChange::Join).await?;
        self.now_owns(line)
    }

    fn now_owns(&self, line: &Line) -> Answer<()> {
        self.book.change_settings(|s| {
            s.owned.insert(line.desk.id);
        })?;
        self.book
            .set_desk_relay(line.desk.id, line.hello().and_then(|h| h.relay));
        Ok(self.book.registered(&line.desk)?)
    }

    async fn publish_registry(&self, line: &Line, change: &RegistryChange) -> Answer<()> {
        let mut result = Err(DeskError::Conflict(None));
        for _ in 0..TRIES {
            let stored = newest_registry(line).await?;
            let known = stored.as_ref().and_then(|doc| doc.open_as::<Registry>().ok());
            if known.is_some_and(|r| change.is_done(r.content(), &self.book.me)) {
                return Ok(());
            }
            let signed = self
                .book
                .vault
                .sign_registry(&line.desk.id, change, stored.as_ref())?;
            let set = line.ask::<Value>("set_registry", json!({"doc": signed})).await;
            result = set.map(|_| ());
            match &result {
                Err(DeskError::Conflict(_)) => sleep(random_ms(50, 500)).await,
                _ => break,
            }
        }
        Ok(result?)
    }

    /// The one with this key, or the only one that allows it.
    pub(crate) async fn desk_for_new_room(&self, wanted: Option<Id>) -> Answer<Arc<Line>> {
        let lines: Vec<Arc<Line>> = match wanted {
            Some(id) => vec![self.known_desk(&id)?],
            None => {
                let desks = self.book.desks();
                desks.iter().filter_map(|d| self.line(d).ok()).collect()
            }
        };
        let asked = lines.iter().map(|line| self.connect(line, Shown::Nothing));
        let mut allowed = Vec::new();
        let mut why = Failure::from(Refused::NotAllowed);
        for (line, hello) in lines.iter().zip(join_all(asked).await) {
            match hello {
                Ok(hello) if hello.rights.create => allowed.push(line.clone()),
                Ok(_) => {}
                Err(e) => why = e.into(),
            }
        }
        let first = allowed.pop().ok_or(why)?;
        match allowed.is_empty() {
            true => Ok(first),
            false => Err(Failure::new("which_desk", "several front desks allow it")),
        }
    }
}
