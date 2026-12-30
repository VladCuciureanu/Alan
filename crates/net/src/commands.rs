//! The requests of `DESIGN.md`, "Service pipe".

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use alan_core::{
    Id, Refused, RulesChange, Signer,
    addresses::home,
    code::InviteCode,
    desk::Desk,
    documents::{self, More, Registry, Site, Who},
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
    control::{DeskError, Line},
    daemon::{Daemon, Failure},
    node::is_label,
    store::RelayHost,
    sync::Keeper,
    util::{fill, new_secret, random, random_ms, unix_now},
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
        /// The key of a front desk.
        desk: Option<Id>,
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
    AdminOverview {},
    AdminCreators {
        device: Id,
        allowed: bool,
    },
    AdminBan {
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
    /// Has admin rights on this system. Without them the Alan key signs nothing: any program of the owner's account can
    /// open the pipe.
    pub admin: bool,
}

/// This program itself.
pub const OURSELVES: Client = Client {
    connection: None,
    admin: true,
};

type Answer<T = Value> = Result<T, Failure>;

fn bad(message: &str) -> Failure {
    Failure::new("bad_request", message)
}

impl Request {
    pub fn parse(request: Value) -> Answer<Self> {
        serde_json::from_value(request).map_err(|e| bad(&e.to_string()))
    }

    /// What the Alan key signs for it, if it does.
    pub fn registry_change(&self) -> Answer<Option<RegistryChange>> {
        Ok(Some(match self {
            Request::AdminCreators { device, allowed } => RegistryChange::Creator {
                device: *device,
                allowed: *allowed,
            },
            Request::AdminBan { device, banned } => RegistryChange::Ban {
                device: *device,
                banned: *banned,
            },
            _ => return Ok(None),
        }))
    }

    /// Whether the Alan key signs something for it.
    fn needs_admin(&self) -> bool {
        matches!(self, Request::AdminCreators { .. } | Request::AdminBan { .. })
    }
}

impl Daemon {
    /// Answers with the fields that belong next to `ok`.
    pub async fn handle(&self, request: Request, client: Client) -> Answer {
        if request.needs_admin() && !client.admin {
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
                    "admin": book.is_some_and(|b| matches!(b.vault.has_alan_key(), Ok(true))),
                    "state": state,
                }));
            }
            Request::Stats {} => return Ok(self.stats()),
            Request::Off {} => {
                self.off();
                return Ok(json!({}));
            }
            Request::On {} => return self.on(client.connection).await.map(|()| json!({})),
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
            Request::AdminOverview {} => return self.overview().await,
            Request::AdminCreators { .. } | Request::AdminBan { .. } => {
                if let Some(change) = request.registry_change()? {
                    self.change_registry(&change).await?;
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
        let line = keeper.connect_to(&code).await?;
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
        self.ensure_registered().await?;
        text::check_name(name)?;
        let keeper = self.keeper()?;
        let book = &keeper.book;
        let (line, desk) = keeper.desk_for_new_room(desk).await?;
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

    fn needs_alan_key(&self) -> Answer<()> {
        let here = self.keeper()?.book.vault.has_alan_key()?;
        here.then_some(())
            .ok_or(Failure::new("not_allowed", "the Alan key is not on this device"))
    }

    /// Has the next registry signed, on top of the newest one, and publishes it at the front desk that this Alan was
    /// started with.
    pub async fn change_registry(&self, change: &RegistryChange) -> Answer<()> {
        self.needs_alan_key()?;
        self.ensure_registered().await?;
        let keeper = self.keeper()?;
        let line = keeper.home()?;
        let mut result = Err(DeskError::Conflict(None));
        for _ in 0..5 {
            let stored = registry(&line).await?;
            let signed = keeper.book.vault.sign_registry(change, stored.as_ref())?;
            let set = line.ask::<Value>("set_registry", json!({"doc": signed})).await;
            result = set.map(|_| ());
            match &result {
                Err(DeskError::Conflict(_)) => tokio::time::sleep(random_ms(50, 500)).await,
                _ => break,
            }
        }
        Ok(result?)
    }

    /// The front desk knows only ids. Names are those that this device can read in its own rooms.
    async fn overview(&self) -> Answer {
        #[derive(Deserialize)]
        struct Overview {
            rooms: Vec<OneRoom>,
            devices: Vec<OneDevice>,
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
        }
        self.needs_alan_key()?;
        let line = self.keeper()?.home()?;
        let all: Overview = line.ask("overview", json!({})).await?;
        let known = registry(&line).await?;
        let known = known.and_then(|doc| doc.open_as::<Registry>().ok());
        let known = known.as_ref().map(|r| r.content());
        let here = self.keeper()?.book.snapshot();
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
                "version": version.take(32).collect::<String>(),
                "creator": known.is_some_and(|r| r.creators.contains(&d.id)),
                "banned": known.is_some_and(|r| r.banned.contains(&d.id)),
            })
        });
        Ok(json!({"rooms": rooms.collect::<Vec<_>>(), "devices": devices.collect::<Vec<_>>()}))
    }
}

/// Who may create rooms at this front desk, and who is blocked there. For its owner only.
async fn registry(line: &Line) -> Result<Option<Envelope>, DeskError> {
    #[derive(Deserialize)]
    struct Stored {
        doc: Option<Envelope>,
    }
    Ok(line.ask::<Stored>("registry", json!({})).await?.doc)
}

fn new_uuid() -> Uuid {
    uuid::Builder::from_random_bytes(random()).into_uuid()
}

impl Keeper {
    fn known(&self, room: &Id) -> Answer<()> {
        let known = self.book.with_room(room, |_, _| ());
        known.ok_or(Failure::new("not_found", "this device is not in that room"))
    }

    /// The one with this key, or the one that this Alan was started with, or else one that allows it.
    async fn desk_for_new_room(&self, wanted: Option<Id>) -> Answer<(Arc<Line>, Desk)> {
        let home = self.home()?;
        let mut result = Err(Refused::NotAllowed.into());
        let others = self.book.desks().into_iter().filter_map(|d| self.line(&d).ok());
        for line in [home].into_iter().chain(others) {
            if wanted.is_some() && line.key() != wanted {
                continue;
            }
            match self.connect(&line, None).await {
                Ok(hello) if hello.create => {
                    let desk = line.desk().ok_or(Refused::BadDesk)?;
                    return Ok((line, desk));
                }
                Ok(_) => {}
                Err(e) => result = Err(e.into()),
            }
        }
        result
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
