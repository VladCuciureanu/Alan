//! What this device knows and has chosen, on disk and in the packet filter alike.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use alan_core::{
    Id, Refused, Secret, Signer,
    desk::Desk,
    dns::Names,
    documents::MAX_MEMBERS,
    envelope::Envelope,
    filter::{Filter, Hosted, Port},
    rooms::{Access, Change, Right, Room, Rooms},
    sealed::Kind,
};
use iroh::{RelayMode, RelayUrl};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::{
    store::{Settings, StoreError},
    util::{lock, now, unix_now},
    vault::{Loaded, RoomKey, Vault},
};

/// Something that the user hosts for one room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hosting {
    /// Stays the same when the label changes.
    pub id: Uuid,
    pub room: Id,
    pub label: String,
    pub ports: Vec<Port>,
}

/// Between two fetches of a room that documents of others caused.
const BETWEEN_FETCHES: Duration = Duration::from_secs(60);

/// More relays than these are not tried for one friend.
const MOST_RELAYS: usize = 4;

/// Whose documents they are, or who passes them on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    /// The one with this key. It speaks only for the rooms that it keeps.
    Desk(Id),
    Member,
    /// Not permitted, or not yet.
    Visitor,
}

pub struct Book {
    pub vault: Arc<dyn Vault>,
    pub me: Id,
    device: Secret,
    inner: Mutex<Inner>,
    /// Taken after `inner`, never before it.
    filter: Mutex<Filter>,
    changed: watch::Sender<u64>,
    /// Rooms to ask their front desk for, because a document did not fit what is known.
    wanted: Mutex<Wanted>,
    wants: watch::Sender<u64>,
}

#[derive(Default)]
struct Wanted {
    rooms: BTreeSet<Id>,
    /// When each was fetched for this reason.
    fetched: BTreeMap<Id, Instant>,
}

struct Inner {
    rooms: Rooms,
    settings: Settings,
    hosting: Vec<Hosting>,
    access: Option<Access>,
    names: Names,
    /// Who is connected to the front desk of each room, and at which relay: sealed. Only for how often to dial, and where.
    online: BTreeMap<Id, BTreeMap<Id, Option<String>>>,
    /// Rooms that their front desk has closed for this device.
    closed: BTreeSet<Id>,
    /// What each front desk offers to rooms without a relay of their own.
    desk_relays: BTreeMap<Id, RelayUrl>,
    /// Somebody has a newer Alan that this one does not understand.
    met_newer: bool,
}

impl Book {
    pub fn new(vault: Arc<dyn Vault>, loaded: Loaded) -> Result<Self, StoreError> {
        let me = loaded.device.id();
        let damaged = |_| StoreError::Damaged("rooms.json".into());
        let rooms = match loaded.rooms {
            Some(saved) => Rooms::restore(&saved, &loaded.device).map_err(damaged)?,
            None => Rooms::new(&loaded.device),
        };
        let book = Book {
            me,
            device: loaded.device,
            inner: Mutex::new(Inner {
                rooms,
                settings: loaded.settings,
                hosting: Vec::new(),
                access: None,
                names: Names::default(),
                online: BTreeMap::new(),
                closed: BTreeSet::new(),
                desk_relays: BTreeMap::new(),
                met_newer: false,
            }),
            vault,
            filter: Mutex::new(Filter::new()),
            changed: watch::Sender::new(0),
            wanted: Mutex::default(),
            wants: watch::Sender::new(0),
        };
        book.refresh();
        Ok(book)
    }

    pub fn device(&self) -> &Secret {
        &self.device
    }

    /// Wakes up after every change.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    /// This device's address, which follows from its key and never changes.
    pub fn ip(&self) -> Ipv4Addr {
        lock(&self.inner).rooms.ip()
    }

    /// This front desk knows this device now.
    pub fn registered(&self, desk: &Desk) -> Result<(), StoreError> {
        self.registered_as(desk, None)
    }

    /// The same, and how somebody calls it.
    pub fn registered_as(&self, desk: &Desk, name: Option<&str>) -> Result<(), StoreError> {
        let mut inner = lock(&self.inner);
        let same_name = |name| inner.settings.desk_names.get(&desk.id).map(String::as_str) == Some(name);
        if inner.settings.registered && inner.settings.desks.contains(desk) && name.is_none_or(same_name) {
            return Ok(());
        }
        self.vault.save_rooms(&inner.rooms.save())?;
        let mut settings = inner.settings.clone();
        settings.registered = true;
        if !settings.desks.contains(desk) {
            settings.desks.push(desk.clone());
        }
        if let Some(name) = name {
            settings.desk_names.insert(desk.id, name.into());
        }
        self.vault.save_settings(&settings)?;
        inner.settings = settings;
        self.changed.send_modify(|n| *n += 1);
        Ok(())
    }

    /// The front desks of the rooms, and others that know this device.
    pub fn desks(&self) -> Vec<Desk> {
        let inner = lock(&self.inner);
        let mut desks: Vec<Desk> = Vec::new();
        let of_rooms = inner.rooms.rooms().map(Room::desk);
        for desk in of_rooms.chain(&inner.settings.desks) {
            if !desks.contains(desk) {
                desks.push(desk.clone());
            }
        }
        desks
    }

    /// Forgets a front desk that keeps no room of this device. False if it keeps one.
    pub fn forget_desk(&self, desk: &Desk) -> Result<bool, StoreError> {
        if !self.rooms_at(&desk.id).is_empty() {
            return Ok(false);
        }
        self.change_settings(|s| {
            s.desks.retain(|d| d != desk);
            s.owned.remove(&desk.id);
            s.desk_names.remove(&desk.id);
            s.notes.retain(|_, note| note.desk != desk.id);
        })?;
        Ok(true)
    }

    /// Whether a front desk is here only because of a room that this device has left. Others stay until the user
    /// removes them.
    pub fn is_left_over(&self, desk: &Desk) -> bool {
        let settings = self.settings();
        self.rooms_at(&desk.id).is_empty()
            && !settings.desk_names.contains_key(&desk.id)
            && !settings.owned.contains(&desk.id)
    }

    pub fn rooms_at(&self, desk: &Id) -> Vec<Id> {
        let inner = lock(&self.inner);
        let there = inner.rooms.rooms().filter(|r| r.desk().id == *desk);
        there.map(Room::id).collect()
    }

    fn is_at(&self, room: &Id, desk: &Id) -> bool {
        self.with_room(room, |_, r| r.desk().id == *desk) == Some(true)
    }

    pub fn snapshot(&self) -> Rooms {
        lock(&self.inner).rooms.clone()
    }

    pub fn with_room<T>(&self, id: &Id, read: impl FnOnce(&Rooms, &Room) -> T) -> Option<T> {
        let inner = lock(&self.inner);
        Some(read(&inner.rooms, inner.rooms.room(id)?))
    }

    pub fn room_ids(&self) -> Vec<Id> {
        let inner = lock(&self.inner);
        inner.rooms.rooms().map(Room::id).collect()
    }

    /// Changes the rooms as a whole or not at all, and stores them.
    pub fn update<T>(&self, change: impl FnOnce(&mut Rooms) -> Result<T, Refused>) -> Result<T, Refused> {
        let mut inner = lock(&self.inner);
        let mut copy = inner.rooms.clone();
        let result = change(&mut copy)?;
        inner.rooms = copy;
        self.save(&inner);
        self.apply(&mut inner);
        Ok(result)
    }

    /// Checks a document and, if it is new, stores and applies it.
    pub fn accept(&self, envelope: &Envelope, from: From) -> Result<Change, Refused> {
        let mut inner = lock(&self.inner);
        let rooms = &mut inner.rooms;
        let result = match from {
            From::Desk(desk) => {
                let room = room_of(envelope).and_then(|id| rooms.room(&id));
                if room.is_some_and(|r| r.desk().id != desk) {
                    return Err(Refused::OtherDesk);
                }
                rooms.accept_confirmed(envelope, unix_now())
            }
            From::Member | From::Visitor => rooms.accept(envelope, unix_now()),
        };
        if result == Err(Refused::NewerFormat) && from != From::Visitor {
            inner.met_newer = true;
        }
        match &result {
            Ok(change) if change.changed => {
                for warning in &change.warnings {
                    warn!("{}: {warning:?}", envelope.kind);
                }
                self.save(&inner);
                self.apply(&mut inner);
            }
            _ => {}
        }
        result
    }

    /// Accepts what others sent. Older or repeated documents are normal; what does not fit yet makes this device
    /// ask the front desk about `room`, but not for a visitor.
    pub fn take(&self, envelope: &Envelope, room: Option<&Id>, from: From) {
        let result = self.accept(envelope, from);
        match result {
            Ok(Change { held: true, .. })
            | Err(Refused::MissingRules | Refused::WaitsForRules | Refused::MissingInvite) => {
                if from != From::Visitor {
                    room.inspect(|room| self.want(**room));
                }
            }
            Ok(_)
            | Err(
                Refused::Older | Refused::Closed | Refused::Used | Refused::AlreadyIn | Refused::UnknownRoom,
            ) => {}
            Err(e) => info!("refused a {} document from {from:?}: {e}", kind(envelope)),
        }
    }

    fn want(&self, room: Id) {
        if self.knows(&room) {
            lock(&self.wanted).rooms.insert(room);
            self.wants.send_modify(|n| *n += 1);
        }
    }

    fn knows(&self, room: &Id) -> bool {
        lock(&self.inner).rooms.room(room).is_some()
    }

    /// Waits until rooms of this front desk are to be fetched, each at most once in `BETWEEN_FETCHES`, and only while
    /// `may` allows it.
    pub async fn wanted(&self, desk: &Id, may: impl Fn() -> bool) -> BTreeSet<Id> {
        const LOOK_AGAIN: Duration = Duration::from_secs(1);
        let mut wants = self.wants.subscribe();
        loop {
            wants.borrow_and_update();
            let there = self.rooms_at(desk);
            let waiting = {
                let mut wanted = lock(&self.wanted);
                let Wanted { rooms, fetched } = &mut *wanted;
                fetched.retain(|_, at| at.elapsed() < BETWEEN_FETCHES);
                let due: BTreeSet<Id> = rooms
                    .iter()
                    .filter(|r| there.contains(r) && !fetched.contains_key(r))
                    .copied()
                    .collect();
                if !due.is_empty() && may() {
                    rooms.retain(|r| !due.contains(r));
                    fetched.extend(due.iter().map(|r| (*r, Instant::now())));
                    return due;
                }
                rooms.iter().any(|r| there.contains(r))
            };
            if waiting {
                tokio::time::sleep(LOOK_AGAIN).await;
            } else {
                let _ = wants.changed().await;
            }
        }
    }

    fn save(&self, inner: &Inner) {
        if let Err(e) = self.vault.save_rooms(&inner.rooms.save()) {
            error!("cannot store the rooms: {e}");
        }
    }

    /// Follows the clock: rooms expire.
    pub fn refresh(&self) {
        let mut inner = lock(&self.inner);
        if inner.access.as_ref() != Some(&inner.rooms.access(unix_now())) {
            self.apply(&mut inner);
        }
    }

    fn apply(&self, inner: &mut Inner) {
        let now = now();
        let rooms = &inner.rooms;
        let access = rooms.access(now.unix);
        let mut filter = lock(&self.filter);
        filter.set_access(&access, now);
        filter.set_lan_room(rooms.lan_room(inner.settings.lan_room));
        filter.set_find_lan_games(inner.settings.find_lan_games);
        inner.hosting.retain(|h| rooms.room(&h.room).is_some());
        inner.online.retain(|room, _| rooms.room(room).is_some());
        inner.closed.retain(|room| rooms.room(room).is_some());
        if let Err(e) = filter.set_hosted(&hosted(&inner.hosting), now) {
            error!("cannot open the ports: {e}");
        }
        drop(filter);
        inner.names = rooms.visible_names(now.unix);
        inner.access = Some(access);
        self.changed.send_modify(|n| *n += 1);
    }

    pub fn filter<T>(&self, use_it: impl FnOnce(&mut Filter) -> T) -> T {
        use_it(&mut lock(&self.filter))
    }

    pub fn permits(&self, id: &Id) -> bool {
        self.filter(|f| f.permits(id, Instant::now()))
    }

    /// Everybody who may talk to this device now.
    pub fn peers(&self) -> Vec<Id> {
        let inner = lock(&self.inner);
        inner
            .access
            .iter()
            .flat_map(|a| a.peers.keys().copied())
            .collect()
    }

    /// Who has this address here.
    pub fn peer_at(&self, ip: Ipv4Addr) -> Option<Id> {
        let inner = lock(&self.inner);
        let mut peers = inner.access.iter().flat_map(|a| &a.peers);
        peers.find(|(_, peer)| peer.ip == ip).map(|(id, _)| *id)
    }

    /// All names that lead to this device now, with `.alan`.
    pub fn names_of(&self, id: &Id) -> Vec<String> {
        let inner = lock(&self.inner);
        let Some(peer) = inner.access.as_ref().and_then(|a| a.peers.get(id)) else {
            return vec![];
        };
        let names = inner.names.iter().filter(|(_, ip)| *ip == peer.ip);
        names.map(|(name, _)| format!("{name}.alan")).collect()
    }

    /// The rooms through which this device permits another one.
    pub fn shared_rooms(&self, id: &Id) -> Vec<Id> {
        let inner = lock(&self.inner);
        let peer = inner.access.as_ref().and_then(|a| a.peers.get(id));
        peer.map(|p| p.rooms.keys().copied().collect())
            .unwrap_or_default()
    }

    /// The relays that this device looks for: those of the rooms that are on, then those of their front desks. With
    /// whether an owner runs it.
    pub fn relays(&self) -> Vec<(RelayUrl, bool)> {
        let own = self.own_relays(None);
        let inner = lock(&self.inner);
        let on = inner.rooms.rooms().filter(|r| r.is_on());
        let of_desks = on.filter_map(|r| inner.desk_relays.get(&r.desk().id));
        let mut all: Vec<_> = own.into_iter().map(|url| (url, true)).collect();
        for url in of_desks {
            if !all.iter().any(|(known, _)| known == url) {
                all.push((url.clone(), false));
            }
        }
        all
    }

    pub fn set_desk_relay(&self, desk: Id, relay: Option<RelayUrl>) {
        let relays = &mut lock(&self.inner).desk_relays;
        match relay {
            Some(relay) => relays.insert(desk, relay),
            None => relays.remove(&desk),
        };
    }

    /// Where a friend probably is: at the relay that he names through a front desk, else at one that both could use.
    /// Only relays that this device would use anyway, so that nobody can make it connect to an address of their choice.
    pub fn relays_to(&self, id: &Id) -> Vec<RelayUrl> {
        let shared = self.shared_rooms(id);
        let mut own = self.own_relays(Some(id));
        let inner = lock(&self.inner);
        let rooms = || shared.iter().filter_map(|room| inner.rooms.room(room));
        let of_desks = rooms().filter_map(|r| inner.desk_relays.get(&r.desk().id));
        own.extend(of_desks.cloned());
        let public = RelayMode::Default.relay_map();
        let named = rooms().filter_map(|room| {
            let text = inner.online.get(&room.id())?.get(id)?.as_ref()?;
            let url: String = room.open(Kind::Relay, Some(id), text)?;
            let url: RelayUrl = url.parse().ok()?;
            (own.contains(&url) || public.contains(&url)).then_some(url)
        });
        let named: Vec<RelayUrl> = named.collect();
        let best = if named.is_empty() { own } else { named };
        best.into_iter().take(MOST_RELAYS).collect()
    }

    /// The relays that owners run: of the rooms shared with this device, or of all rooms that are on.
    pub fn own_relays(&self, with: Option<&Id>) -> Vec<RelayUrl> {
        let shared = with.map(|id| self.shared_rooms(id));
        let wanted = |r: &&Room| shared.as_ref().is_none_or(|rooms| rooms.contains(&r.id()));
        let inner = lock(&self.inner);
        let on = inner.rooms.rooms().filter(|r| r.is_on());
        let mut relays: Vec<RelayUrl> = Vec::new();
        for url in on.filter(wanted).flat_map(Room::relays) {
            if let Ok(url) = url.parse()
                && !relays.contains(&url)
            {
                relays.push(url);
            }
        }
        relays
    }

    pub fn documents(&self, rooms: &[Id]) -> Vec<Envelope> {
        let inner = lock(&self.inner);
        let known = inner.rooms.rooms();
        known
            .filter(|r| rooms.contains(&r.id()))
            .flat_map(Room::documents)
            .collect()
    }

    pub fn names(&self) -> Names {
        lock(&self.inner).names.clone()
    }

    pub fn settings(&self) -> Settings {
        lock(&self.inner).settings.clone()
    }

    pub fn change_settings(&self, change: impl FnOnce(&mut Settings)) -> Result<(), StoreError> {
        let mut inner = lock(&self.inner);
        let mut settings = inner.settings.clone();
        change(&mut settings);
        self.vault.save_settings(&settings)?;
        inner.settings = settings;
        self.apply(&mut inner);
        Ok(())
    }

    /// The room that gets this device's broadcasts now.
    pub fn lan_room(&self) -> Option<Id> {
        let inner = lock(&self.inner);
        inner.rooms.lan_room(inner.settings.lan_room)
    }

    pub fn hosted_ports(&self) -> BTreeSet<Port> {
        lock(&self.inner)
            .hosting
            .iter()
            .flat_map(|h| h.ports.clone())
            .collect()
    }

    pub fn hosting(&self) -> Vec<Hosting> {
        lock(&self.inner).hosting.clone()
    }

    /// On an error nothing has changed.
    pub fn change_hosting(&self, change: impl FnOnce(&mut Vec<Hosting>)) -> Result<(), Refused> {
        let mut inner = lock(&self.inner);
        let mut hosting = inner.hosting.clone();
        change(&mut hosting);
        Filter::new().set_hosted(&hosted(&hosting), now())?;
        inner.hosting = hosting;
        self.apply(&mut inner);
        Ok(())
    }

    /// What a front desk says about a room that it keeps.
    pub fn set_online(&self, desk: &Id, room: Id, at: impl IntoIterator<Item = (Id, Option<String>)>) {
        if self.is_at(&room, desk) {
            let at = at.into_iter().take(MAX_MEMBERS).collect();
            lock(&self.inner).online.insert(room, at);
        }
    }

    pub fn forget_online(&self, desk: &Id) {
        let there = self.rooms_at(desk);
        lock(&self.inner).online.retain(|room, _| !there.contains(room));
    }

    /// `None` if no front desk has said anything about a room shared with this device.
    pub fn is_online(&self, id: &Id) -> Option<bool> {
        let shared = self.shared_rooms(id);
        let inner = lock(&self.inner);
        let mut said = shared.iter().filter_map(|room| inner.online.get(room)).peekable();
        said.peek()?;
        Some(said.any(|at| at.contains_key(id)))
    }

    /// Whether somebody sent something that only a newer Alan understands.
    pub fn met_newer(&self) -> bool {
        lock(&self.inner).met_newer
    }

    /// What a front desk says about a room that it keeps.
    pub fn set_closed(&self, desk: &Id, room: Id, closed: bool) {
        if !self.is_at(&room, desk) {
            return;
        }
        let mut inner = lock(&self.inner);
        match closed {
            true => inner.closed.insert(room),
            false => inner.closed.remove(&room),
        };
    }

    pub fn is_closed(&self, room: &Id) -> bool {
        lock(&self.inner).closed.contains(room)
    }

    /// Whether the key of the room is on this device.
    pub fn owns(&self, room: &Id) -> bool {
        self.vault.has_room_key(room).unwrap_or_else(|e| {
            error!("cannot use the key of the room: {e}");
            false
        })
    }

    /// With what this device signs for a room: the room key if it is here, else its own.
    pub fn signer(&self, room: &Id) -> Box<dyn Signer> {
        match self.owns(room) {
            true => Box::new(RoomKey {
                vault: self.vault.clone(),
                room: *room,
            }),
            false => Box::new(self.device.clone()),
        }
    }

    pub fn may(&self, room: &Id, right: Right) -> bool {
        let signer = self.signer(room).id();
        self.with_room(room, |rooms, r| {
            rooms.may(r, &signer, right) || rooms.may(r, &self.me, right)
        })
        .unwrap_or(false)
    }
}

fn hosted(hosting: &[Hosting]) -> Vec<Hosted> {
    let one = |h: &Hosting, port: &Port| Hosted {
        room: h.room,
        port: *port,
        expires: None,
    };
    hosting
        .iter()
        .flat_map(|h| h.ports.iter().map(move |p| one(h, p)))
        .collect()
}

/// The room that a document claims to be of. Not checked.
pub fn room_of(document: &Envelope) -> Option<Id> {
    #[derive(Deserialize)]
    struct OfRoom {
        room: Id,
    }
    let payload = data_encoding::BASE64.decode(document.payload.as_bytes()).ok()?;
    serde_json::from_slice::<OfRoom>(&payload).ok().map(|p| p.room)
}

/// The type is a stranger's text until it is checked.
fn kind(envelope: &Envelope) -> &str {
    match envelope.kind.as_str() {
        known @ ("room" | "rules" | "members" | "invite" | "join") => known,
        _ => "unknown",
    }
}
