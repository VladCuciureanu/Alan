//! The requests of `DESIGN.md`, "Service pipe".

use alan_core::{
    Id, Refused, RulesChange, Signer,
    code::InviteCode,
    documents::{self, More, Site, Who},
    envelope::Envelope,
    filter::Port,
    request::registration_proof,
    rooms::{LanRoom, Right, Rooms},
    text,
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    book::Hosting,
    control::{DeskError, Shown},
    daemon::{Daemon, Failure},
    node::is_label,
    store::RelayHost,
    sync::Keeper,
    util::{fill, new_secret, random, unix_now},
    vault::{RegistryChange, RoomKey},
};

const PROTOCOL: u32 = 2;
const MAX_PORTS: usize = 32;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Hello {
        protocol: u32,
    },
    On {},
    Off {},
    SetName {
        name: String,
    },
    Join {
        code: String,
    },
    Leave {
        room: Id,
    },
    SwitchRoom {
        room: Id,
        on: bool,
    },
    LanRoom {
        room: Option<Id>,
    },
    FindLanGames {
        on: bool,
    },
    Host {
        room: Id,
        ports: Vec<Port>,
        label: String,
        /// Something that is hosted already, to change it.
        game: Option<Uuid>,
    },
    Unhost {
        game: Uuid,
    },
    CreateRoom {
        name: String,
        /// The key of a front desk. Needed if several allow it.
        desk: Option<Id>,
    },
    /// Contacts nobody.
    ReadCode {
        text: String,
    },
    /// A pass, a setup link, or the backup code of an owner.
    AddDesk {
        code: String,
    },
    RestoreRoom {
        code: String,
    },
    ForgetDesk {
        desk: Id,
    },
    /// The user has kept the owner's backup code.
    BackupKept {
        desk: Id,
    },
    MakePass {
        desk: Id,
        /// How the front desk is shown to who gets it.
        name: String,
        uses: u32,
        days: u32,
        create: bool,
        note: String,
    },
    ClosePass {
        desk: Id,
        pass: Id,
    },
    Passes {
        desk: Id,
    },
    DeskRules {
        desk: Id,
        invites_let_in: bool,
    },
    Rules {
        room: Id,
        name: Option<String>,
        admins: Option<Vec<Id>>,
        invite: Option<Who>,
        remove: Option<Who>,
        names_by: Option<Who>,
    },
    Invite {
        room: Id,
        label: String,
        hours: u32,
    },
    CancelInvite {
        room: Id,
        invite: Id,
    },
    RemoveMember {
        room: Id,
        device: Id,
    },
    SetOnly {
        room: Id,
        device: Id,
        only: Option<Vec<Id>>,
    },
    SetMachine {
        room: Id,
        device: Id,
        machine: bool,
    },
    SetSite {
        room: Id,
        /// One that exists already, to change it.
        site: Option<Uuid>,
        name: String,
        device: Id,
        #[serde(default)]
        short: bool,
    },
    RemoveSite {
        room: Id,
        site: Uuid,
    },
    DeleteRoom {
        room: Id,
    },
    RelayHost {
        on: bool,
        url: String,
    },
    AdminOverview {
        desk: Id,
    },
    AdminCreators {
        desk: Id,
        device: Id,
        allowed: bool,
    },
    AdminBan {
        desk: Id,
        device: Id,
        banned: bool,
    },
    /// Extension of the contract, for tests and for looking into problems: traffic and refused packets.
    Stats {},
}

/// Who asks.
#[derive(Debug, Clone, Copy)]
pub struct Client {
    /// Owns the network if it switches on.
    pub connection: Option<u64>,
    /// Has admin rights on this system. Without them no registry is signed: any program of the owner's account can
    /// open the pipe.
    pub admin: bool,
}

/// This program itself.
pub const OURSELVES: Client = Client {
    connection: None,
    admin: true,
};

pub(crate) type Answer<T = Value> = Result<T, Failure>;

pub(crate) fn bad(message: &str) -> Failure {
    Failure::new("bad_request", message)
}

impl Request {
    pub fn parse(request: Value) -> Answer<Self> {
        serde_json::from_value(request).map_err(|e| bad(&e.to_string()))
    }

    /// What the owner key of a front desk signs for it, if an administrator asks.
    pub fn registry_change(&self) -> Option<(Id, RegistryChange)> {
        Some(match *self {
            Request::AdminCreators {
                desk,
                device,
                allowed,
            } => (desk, RegistryChange::Creator { device, allowed }),
            Request::AdminBan { desk, device, banned } => (desk, RegistryChange::Ban { device, banned }),
            Request::DeskRules { desk, invites_let_in } => {
                (desk, RegistryChange::InvitesLetIn(invites_let_in))
            }
            _ => return None,
        })
    }
}

impl Daemon {
    /// Answers with the fields that belong next to `ok`.
    pub async fn handle(&self, request: Request, client: Client) -> Answer {
        if request.registry_change().is_some() && !client.admin {
            return Err(Failure::new("needs_admin", "this needs admin rights"));
        }
        match request {
            Request::Hello { protocol } => {
                if protocol != PROTOCOL {
                    return Err(bad("another version of the protocol"));
                }
                self.show();
                let book = self.book();
                let state: Value = serde_json::from_str(&self.states().borrow()).unwrap_or_default();
                return Ok(json!({
                    "version": env!("CARGO_PKG_VERSION"),
                    "admin": book.is_some_and(|b| !b.settings().owned.is_empty()),
                    "state": state,
                }));
            }
            Request::Stats {} => return Ok(self.stats()),
            Request::Off {} => {
                self.off();
                return Ok(json!({}));
            }
            Request::On {} => return self.on(client.connection).map(|()| json!({})),
            _ => {}
        }
        let keeper = self.keeper()?;
        let book = &keeper.book;
        match request {
            Request::Hello { .. } | Request::Stats {} | Request::Off {} | Request::On {} => {}
            Request::SetName { name } => {
                text::check_display_name(&name)?;
                book.change_settings(|s| s.name = name)?;
            }
            Request::Join { code } => return self.join(&code).await.map(|room| json!({"room": room})),
            Request::Leave { room } => {
                book.update(|rooms| rooms.leave(&room))?;
                book.vault.delete_room_key(&room)?;
            }
            Request::SwitchRoom { room, on } => book.update(|rooms| rooms.switch(&room, on))?,
            Request::LanRoom { room } => {
                if let Some(room) = &room {
                    keeper.known(room)?;
                }
                let choice = room.map_or(LanRoom::Nobody, LanRoom::Room);
                book.change_settings(|s| s.lan_room = choice)?;
            }
            Request::FindLanGames { on } => book.change_settings(|s| s.find_lan_games = on)?,
            Request::Host {
                room,
                ports,
                label,
                game,
            } => {
                keeper.known(&room)?;
                if label.is_empty() || !is_label(&label) || ports.is_empty() || ports.len() > MAX_PORTS {
                    return Err(bad("a game has a name and 1 to 32 ports"));
                }
                let id = game.unwrap_or_else(new_uuid);
                book.change_hosting(|all| {
                    all.retain(|h| h.id != id);
                    all.push(Hosting {
                        id,
                        room,
                        label,
                        ports,
                    });
                })?;
                return Ok(json!({"game": id}));
            }
            Request::Unhost { game } => book.change_hosting(|all| all.retain(|h| h.id != game))?,
            Request::CreateRoom { name, desk } => return self.create_room(&name, desk).await,
            Request::ReadCode { text } => return self.read_code(&text),
            Request::AddDesk { code } => return self.add_desk(&code).await,
            Request::RestoreRoom { code } => {
                return self.restore_room(&code).await.map(|room| json!({"room": room}));
            }
            Request::ForgetDesk { desk } => self.forget_desk(&desk).await?,
            Request::BackupKept { desk } => self.backup_kept(&desk)?,
            Request::MakePass {
                desk,
                name,
                uses,
                days,
                create,
                note,
            } => return self.make_pass(&desk, &name, (uses, days), create, note).await,
            Request::ClosePass { desk, pass } => self.close_pass(&desk, &pass).await?,
            Request::Passes { desk } => return self.passes(&desk).await,
            Request::Rules {
                room,
                name,
                admins,
                invite,
                remove,
                names_by,
            } => {
                let change = RulesChange {
                    name,
                    admins,
                    invite,
                    remove,
                    names_by,
                    relays: None,
                };
                keeper.change_rules(&room, change).await?;
            }
            Request::Invite { room, label, hours } => {
                keeper.known(&room)?;
                if hours == 0 {
                    return Err(bad("an invite is valid for at least an hour"));
                }
                let (key, valid) = (new_secret(), u64::from(hours) * 3600);
                let invite = |rooms: &Rooms, signer: &dyn Signer, now| {
                    rooms
                        .invite(&room, signer, key.clone(), &label, valid, now, &mut fill)
                        .map(|(doc, _)| vec![doc])
                };
                keeper.change(&room, invite).await?;
                let desk = book.with_room(&room, |_, r| r.desk().clone());
                let desk = desk.ok_or(Refused::UnknownRoom)?;
                let code = InviteCode { room, key, desk };
                // A plain member's ends sooner than asked.
                let invite = code.key.id();
                let expires = book.with_room(&room, |_, r| {
                    let mut all = r.invites().map(|(i, _)| i.content());
                    all.find(|i| i.invite == invite).map(|i| i.expires)
                });
                return Ok(json!({"link": code.link(), "expires": expires.flatten()}));
            }
            Request::CancelInvite { room, invite } => {
                keeper.known(&room)?;
                keeper.cancel_invite(&room, &invite).await?;
            }
            Request::RemoveMember { room, device } => {
                keeper.known(&room)?;
                keeper
                    .change(&room, |r, s, now| r.remove(&room, s, &device, now, &mut fill))
                    .await?;
            }
            Request::SetOnly { room, device, only } => {
                keeper.known(&room)?;
                let set = |r: &Rooms, s: &dyn Signer, now| {
                    r.set_only(&room, s, &device, only.clone(), now, &mut fill)
                        .map(|d| vec![d])
                };
                keeper.change(&room, set).await?;
            }
            Request::SetMachine {
                room,
                device,
                machine,
            } => {
                keeper.known(&room)?;
                let set = |r: &Rooms, s: &dyn Signer, now| {
                    r.set_machine(&room, s, &device, machine, now, &mut fill)
                        .map(|d| vec![d])
                };
                keeper.change(&room, set).await?;
            }
            Request::SetSite {
                room,
                site,
                name,
                device,
                short,
            } => {
                keeper.known(&room)?;
                let id = site.unwrap_or_else(new_uuid);
                let site = Site {
                    id,
                    name,
                    device,
                    short,
                    more: More::new(),
                };
                let set = |r: &Rooms, s: &dyn Signer, now| {
                    r.set_site(&room, s, site.clone(), now, &mut fill)
                        .map(|d| vec![d])
                };
                keeper.change(&room, set).await?;
                return Ok(json!({"site": id}));
            }
            Request::RemoveSite { room, site } => {
                keeper.known(&room)?;
                let remove = |r: &Rooms, s: &dyn Signer, now| {
                    r.remove_site(&room, s, &site, now, &mut fill).map(|d| vec![d])
                };
                keeper.change(&room, remove).await?;
            }
            Request::DeleteRoom { room } => {
                keeper.known(&room)?;
                keeper.tell(&room, "delete", json!({"room": room})).await?;
                book.update(|rooms| rooms.leave(&room))?;
                book.vault.delete_room_key(&room)?;
            }
            Request::RelayHost { on, url } => keeper.set_relay_host(RelayHost { on, url }).await?,
            Request::AdminOverview { desk } => return self.overview(&desk).await,
            Request::AdminCreators { .. } | Request::AdminBan { .. } | Request::DeskRules { .. } => {
                if let Some((desk, change)) = request.registry_change() {
                    self.change_registry(&desk, &change).await?;
                }
            }
        }
        Ok(json!({}))
    }

    pub async fn join(&self, code: &str) -> Answer<Id> {
        #[derive(Deserialize)]
        struct Invited {
            doc: Option<Envelope>,
            docs: Option<Vec<Envelope>>,
        }
        #[derive(Deserialize)]
        struct Joined {
            docs: Vec<Envelope>,
        }
        let keeper = self.keeper()?;
        let book = &keeper.book;
        let code = InviteCode::parse(code)?;
        let (room, desk) = (code.room, code.desk.clone());
        if book.with_room(&room, |_, r| *r.desk() != desk) == Some(true) {
            return Err(Refused::OtherDesk.into());
        }
        keeper.check_code(&desk)?;
        let line = keeper.line(&desk)?;
        keeper.connect(&line, Shown::Invite(&code)).await?;
        let settings = book.settings();
        let proof = registration_proof(&code.key, &book.me);
        let asked = json!({"room": room, "invite": code.key.id(), "proof": proof});
        let invited: Invited = line.ask("invite", asked).await?;
        let join = |invite: &Envelope| {
            let device = book.device();
            code.join(invite, device, &settings.name, settings.machine, &mut fill)
        };
        let (documents, secret) = match (invited.doc, invited.docs) {
            (Some(invite), _) => {
                let (join, secret) = join(&invite)?;
                let joined: Joined = line.ask("join", json!({"doc": join})).await?;
                (joined.docs, Some(secret))
            }
            // It is in the room already. Until an admin has written it into the list, only the invite has the secret.
            (None, Some(docs)) => {
                let secret = docs.iter().find_map(|d| join(d).ok()).map(|(_, secret)| secret);
                (docs, secret)
            }
            _ => return Err(DeskError::Down("the answer makes no sense".into()).into()),
        };
        book.update(|rooms| {
            rooms.add_room(room, desk.clone())?;
            if let Some(secret) = secret {
                rooms.know_secret(secret)?;
            }
            for document in &documents {
                let base = matches!(document.kind.as_str(), "room" | "rules" | "members");
                match rooms.accept_confirmed(document, unix_now()) {
                    // Of the invites and joins of others, some may not count any more.
                    Err(e) if base && e != Refused::Older => return Err(e),
                    _ => {}
                }
            }
            let joined = rooms.room(&room).ok_or(Refused::UnknownRoom)?;
            let me = rooms.me();
            match rooms.members(joined).iter().any(|m| m.id == me) {
                true => Ok(()),
                false => Err(Refused::NotAMember),
            }
        })?;
        book.set_closed(&desk.id, room, false);
        Ok(room)
    }

    async fn create_room(&self, name: &str, desk: Option<Id>) -> Answer {
        text::check_name(name)?;
        let keeper = self.keeper()?;
        let book = &keeper.book;
        let line = keeper.desk_for_new_room(desk).await?;
        let desk = line.desk.clone();
        let rooms = book.snapshot();
        // Before the room exists: without its key nobody could ever change it.
        let (room, backup) = book.vault.create_room_key(&desk)?;
        let key = RoomKey {
            vault: book.vault.clone(),
            room,
        };
        let new = match rooms.new_room(&key, &desk, name, &book.settings().name, unix_now(), &mut fill) {
            Ok(new) => new,
            Err(e) => {
                book.vault.delete_room_key(&room)?;
                return Err(e.into());
            }
        };
        let asked = json!({"room": new.room, "rules": new.rules, "members": new.members});
        if let Err(e) = line.ask::<Value>("create", asked).await {
            book.vault.delete_room_key(&new.id)?;
            return Err(e.into());
        }
        book.update(|rooms| {
            rooms.add_room(new.id, desk.clone())?;
            for document in [&new.room, &new.rules, &new.members] {
                rooms.accept(document, unix_now())?;
            }
            Ok(())
        })?;
        if let Some(relay) = book.settings().relay_host.filter(|r| r.on) {
            keeper.offer_relay(&new.id, None, Some(&relay.url)).await?;
        }
        Ok(json!({"room": new.id, "backup": backup}))
    }
}

fn new_uuid() -> Uuid {
    uuid::Builder::from_random_bytes(random()).into_uuid()
}

impl Keeper {
    fn known(&self, room: &Id) -> Answer<()> {
        let known = self.book.with_room(room, |_, _| ());
        known.ok_or(Failure::new("not_found", "this device is not in that room"))
    }

    async fn tell(&self, room: &Id, what: &str, fields: Value) -> Result<Value, DeskError> {
        self.line_of(room)?.ask(what, fields).await
    }

    async fn change_rules(&self, room: &Id, change: RulesChange) -> Answer<()> {
        self.known(room)?;
        if !self.book.owns(room) {
            return Err(Refused::NotAllowed.into());
        }
        let build =
            |rooms: &Rooms, key: &dyn Signer, now| rooms.change_rules(key, change.clone(), now, &mut fill);
        Ok(self.change(room, build).await?)
    }

    async fn cancel_invite(&self, room: &Id, invite: &Id) -> Answer<()> {
        // An invite that the front desk no longer has can still be with other members.
        let told = self.tell(room, "uninvite", json!({"room": room, "invite": invite}));
        match told.await {
            Err(DeskError::Refused { code, .. }) if code == "not_found" => {}
            result => drop(result?),
        }
        if self.book.may(room, Right::SignMembers) {
            let close = |rooms: &Rooms, signer: &dyn Signer, now| {
                rooms
                    .close_invite(room, signer, invite, now, &mut fill)
                    .map(|d| vec![d])
            };
            return Ok(self.change(room, close).await?);
        }
        Ok(self
            .book
            .update(|rooms| rooms.forget_invite(room, invite, unix_now()))?)
    }

    async fn set_relay_host(&self, new: RelayHost) -> Answer<()> {
        if new.on {
            documents::check_relay(&new.url)?;
        }
        let old = self.book.settings().relay_host;
        for room in self.book.room_ids() {
            if self.book.owns(&room) {
                let old = old.as_ref().map(|r| r.url.as_str());
                self.offer_relay(&room, old, new.on.then_some(&new.url)).await?;
            }
        }
        Ok(self.book.change_settings(|s| s.relay_host = Some(new))?)
    }

    /// Puts our relay first in the rules of a room of ours, in place of the old one.
    async fn offer_relay(&self, room: &Id, old: Option<&str>, new: Option<&str>) -> Answer<()> {
        let known = self.book.with_room(room, |_, r| r.relays());
        let known = known.unwrap_or_default();
        let others = known
            .iter()
            .filter(|r| Some(r.as_str()) != old && Some(r.as_str()) != new);
        let relays: Vec<String> = new.map(String::from).into_iter().chain(others.cloned()).collect();
        if relays == known {
            return Ok(());
        }
        let change = RulesChange {
            relays: Some(relays),
            ..RulesChange::default()
        };
        self.change_rules(room, change).await
    }
}
