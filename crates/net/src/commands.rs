//! The requests of `DESIGN.md`, "Service pipe".

use std::collections::{BTreeMap, BTreeSet};

use alan_core::{
    Id, Refused, RulesChange, Signer,
    code::InviteCode,
    documents::{self, ShortName, Who},
    filter::Port,
    rooms::{LanRoom, Right, Rooms},
    text,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    book::{From, Hosting},
    control::ControlError,
    daemon::{Daemon, Failure},
    node::is_label,
    store::RelayHost,
    sync::Keeper,
    util::{new_secret, random_ms, unix_now},
    vault::{RegistryChange, RoomKey},
};

const PROTOCOL: u32 = 1;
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
    },
    Unhost {
        label: String,
    },
    CreateRoom {
        name: String,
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
    SetNameEntry {
        room: Id,
        name: String,
        device: Option<Id>,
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
    AdminNames {
        name: String,
        device: Option<Id>,
        room: Option<Id>,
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
            Request::AdminNames { name, device, room } => {
                text::check_name(name)?;
                let to = match (device, room) {
                    (Some(id), Some(room)) => Some(ShortName { id: *id, room: *room }),
                    (None, _) => None,
                    _ => return Err(bad("a name needs a room")),
                };
                let name = name.clone();
                RegistryChange::Name { name, to }
            }
            _ => return Ok(None),
        }))
    }

    /// Whether the Alan key signs something for it.
    fn needs_admin(&self) -> bool {
        matches!(
            self,
            Request::AdminCreators { .. } | Request::AdminBan { .. } | Request::AdminNames { .. }
        )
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
            Request::Host { room, ports, label } => {
                keeper.known(&room)?;
                if label.is_empty() || !is_label(&label) || ports.is_empty() || ports.len() > MAX_PORTS {
                    return Err(bad("a game has a name and 1 to 32 ports"));
                }
                book.change_hosting(|all| {
                    all.retain(|h| h.label != label);
                    all.push(Hosting { room, label, ports });
                })?;
            }
            Request::Unhost { label } => book.change_hosting(|all| all.retain(|h| h.label != label))?,
            Request::CreateRoom { name } => return self.create_room(&name).await,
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
                        .invite(&room, signer, key.clone(), &label, valid, now)
                        .map(|(doc, _)| vec![doc])
                };
                keeper.change(&room, invite).await?;
                let code = InviteCode { room, key };
                // A plain member's ends sooner than asked.
                let invite = code.key.id();
                let expires = book.with_room(&room, |_, r| {
                    let mut all = r.invites().map(|(i, _)| i.content());
                    all.find(|i| i.invite == invite).map(|i| i.expires)
                });
                return Ok(json!({"link": code.link(&keeper.control.host()), "expires": expires.flatten()}));
            }
            Request::CancelInvite { room, invite } => {
                keeper.known(&room)?;
                keeper.cancel_invite(&room, &invite).await?;
            }
            Request::RemoveMember { room, device } => {
                keeper.known(&room)?;
                keeper
                    .change(&room, |r, s, now| r.remove(&room, s, &device, now))
                    .await?;
            }
            Request::SetOnly { room, device, only } => {
                keeper.known(&room)?;
                let set = |r: &Rooms, s: &dyn Signer, now| {
                    r.set_only(&room, s, &device, only.clone(), now).map(|d| vec![d])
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
                    r.set_machine(&room, s, &device, machine, now).map(|d| vec![d])
                };
                keeper.change(&room, set).await?;
            }
            Request::SetNameEntry { room, name, device } => {
                keeper.known(&room)?;
                let set = |r: &Rooms, s: &dyn Signer, now| {
                    r.set_name_entry(&room, s, &name, device, now).map(|d| vec![d])
                };
                keeper.change(&room, set).await?;
            }
            Request::DeleteRoom { room } => {
                keeper.known(&room)?;
                keeper.note(keeper.control.delete_room(&room).await)?;
                book.update(|rooms| rooms.leave(&room))?;
                book.vault.delete_room_key(&room)?;
            }
            Request::RelayHost { on, url } => keeper.set_relay_host(RelayHost { on, url }).await?,
            Request::AdminOverview {} => return self.overview().await,
            Request::AdminCreators { .. } | Request::AdminBan { .. } | Request::AdminNames { .. } => {
                if let Some(change) = request.registry_change()? {
                    self.change_registry(&change).await?;
                }
            }
        }
        Ok(json!({}))
    }

    pub async fn join(&self, code: &str) -> Answer<Id> {
        let keeper = self.keeper()?;
        let book = &keeper.book;
        let code = InviteCode::parse(code)?;
        // Also a device that has an address: the service forgets those that were in no room for long.
        let address = keeper.note(keeper.control.register(Some(&code)).await);
        match (address, book.address()) {
            // The code may be used up by this very device, or the room be deleted: joining says it better.
            (Err(ControlError::Refused { .. }), Some(_)) => {}
            (address, _) => book.registered(address?)?,
        }
        let address = book
            .address()
            .ok_or(Failure::new("control_down", "no address yet"))?;
        let settings = book.settings();
        let join = code.join(book.device(), &settings.name, &address, settings.machine)?;
        let view = keeper.note(keeper.control.join(&join).await)?;
        let room = code.room;
        book.update(|rooms| {
            rooms.add_room(room)?;
            for document in view.documents() {
                let base = matches!(document.kind.as_str(), "room" | "rules" | "members");
                match rooms.accept_confirmed(&document, unix_now()) {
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
        book.set_closed(room, false);
        Ok(room)
    }

    async fn create_room(&self, name: &str) -> Answer {
        self.ensure_address().await?;
        let keeper = self.keeper()?;
        let book = &keeper.book;
        text::check_name(name)?;
        let rooms = book.snapshot().ok_or(Refused::UnknownRoom)?;
        // Before the room exists: without its key nobody could ever change it.
        let (room, backup) = book.vault.create_room_key()?;
        let key = RoomKey {
            vault: book.vault.clone(),
            room,
        };
        let new = match rooms.new_room(&key, name, &book.settings().name, unix_now()) {
            Ok(new) => new,
            Err(e) => {
                book.vault.delete_room_key(&room)?;
                return Err(e.into());
            }
        };
        let created = keeper
            .control
            .create_room(&new.room, &new.rules, &new.members)
            .await;
        if let Err(e) = keeper.note(created) {
            book.vault.delete_room_key(&new.id)?;
            return Err(e.into());
        }
        book.update(|rooms| {
            rooms.add_room(new.id)?;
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

    /// Has the next registry signed, on top of the newest one, and publishes it.
    pub async fn change_registry(&self, change: &RegistryChange) -> Answer<()> {
        self.needs_alan_key()?;
        self.ensure_address().await?;
        let keeper = self.keeper()?;
        let mut result = Err(ControlError::Conflict(None));
        for _ in 0..5 {
            let stored = keeper.note(keeper.control.registry().await)?;
            if let Some(stored) = &stored {
                keeper.book.take(stored, None, From::ControlService);
            }
            let known = keeper.book.snapshot();
            let known = known.as_ref().and_then(|r| r.registry()).map(|r| r.envelope());
            let signed = keeper.book.vault.sign_registry(change, known)?;
            result = keeper.note(keeper.control.put_registry(&signed).await);
            match &result {
                Ok(()) => {
                    keeper.book.accept(&signed, From::ControlService)?;
                    return Ok(());
                }
                Err(ControlError::Conflict(_)) => tokio::time::sleep(random_ms(50, 500)).await,
                Err(_) => break,
            }
        }
        Ok(result?)
    }

    async fn overview(&self) -> Answer {
        self.needs_alan_key()?;
        let keeper = self.keeper()?;
        let mut rooms = keeper.note(keeper.control.admin("rooms").await)?;
        let mut devices = keeper.note(keeper.control.admin("devices").await)?;
        keeper.fetch_registry().await?;
        let known = keeper.book.snapshot();
        let registry = known.as_ref().and_then(|r| r.registry()).map(|r| r.content());
        let listed = |ids: Option<&Vec<Id>>, id: &Value| {
            let id = id.as_str().unwrap_or_default();
            ids.is_some_and(|ids| ids.iter().any(|i| i.to_string() == id))
        };

        let mut names = BTreeMap::new();
        let nothing = Vec::new();
        let list = |v: &Value, key: &str| v[key].as_array().unwrap_or(&nothing).clone();
        let mut shown_rooms = Vec::new();
        for room in rooms["rooms"].as_array_mut().into_iter().flatten() {
            let (members, joins) = (list(room, "members"), list(room, "joins"));
            let mut ids = BTreeSet::new();
            for member in joins.iter().chain(&members) {
                let id = member["id"].as_str().unwrap_or_default().to_string();
                names.insert(id.clone(), member["name"].clone());
                ids.insert(id);
            }
            shown_rooms.push(json!({
                "id": room["id"], "name": room["name"], "created_by": room["created_by"],
                "members": ids.len(), "online": list(room, "online").len(),
            }));
        }
        let mut shown_devices = Vec::new();
        for device in devices["devices"].as_array_mut().into_iter().flatten() {
            let id = &device["id"];
            shown_devices.push(json!({
                "id": id, "ip": device["ip"], "last_seen": device["seen"], "online": device["online"],
                "name": names.get(id.as_str().unwrap_or_default()).cloned().unwrap_or("".into()),
                "version": device["version"].as_str().unwrap_or_default(),
                "creator": listed(registry.map(|r| &r.creators), id),
                "banned": listed(registry.map(|r| &r.banned), id),
            }));
        }
        let short = registry.into_iter().flat_map(|r| &r.names);
        let short = short.map(|(name, to)| json!({"name": name, "id": to.id, "room": to.room}));
        let short: Vec<Value> = short.collect();
        Ok(json!({"rooms": shown_rooms, "devices": shown_devices, "names": short}))
    }
}

impl Keeper {
    fn known(&self, room: &Id) -> Answer<()> {
        let known = self.book.with_room(room, |_, _| ());
        known.ok_or(Failure::new("not_found", "this device is not in that room"))
    }

    async fn change_rules(&self, room: &Id, change: RulesChange) -> Answer<()> {
        self.known(room)?;
        if !self.book.owns(room) {
            return Err(Refused::NotAllowed.into());
        }
        let build = |rooms: &Rooms, key: &dyn Signer, now| rooms.change_rules(key, change.clone(), now);
        Ok(self.change(room, build).await?)
    }

    async fn cancel_invite(&self, room: &Id, invite: &Id) -> Answer<()> {
        // An invite that the service no longer has can still be with other members.
        match self.note(self.control.delete_invite(room, invite).await) {
            Err(ControlError::Refused { code, .. }) if code == "not_found" => {}
            result => result?,
        }
        if self.book.may(room, Right::SignMembers) {
            let close = |rooms: &Rooms, signer: &dyn Signer, now| {
                rooms.close_invite(room, signer, invite, now).map(|d| vec![d])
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
        let known = self
            .book
            .with_room(room, |_, r| r.rules().map(|rules| rules.relays.clone()));
        let known = known.flatten().unwrap_or_default();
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
