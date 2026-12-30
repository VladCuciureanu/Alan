//! What this device knows and has chosen, on disk and in the packet filter alike.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use alan_core::{
    Id, Refused, RootKeys, Secret, Signer,
    addresses::Address,
    dns::Names,
    documents::MAX_MEMBERS,
    envelope::Envelope,
    filter::{Filter, Hosted, Port},
    rooms::{Access, Change, Right, Room, Rooms},
};
use iroh::RelayUrl;
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, watch};
use tracing::{error, info, warn};

use crate::{
    daemon::Failure,
    store::{Settings, StoreError},
    util::{lock, now, unix_now},
    vault::{Loaded, RoomKey, Vault},
};

/// Something that the user hosts for one room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hosting {
    pub room: Id,
    pub label: String,
    pub ports: Vec<Port>,
}

/// Between two fetches of a room that documents of others caused.
const BETWEEN_FETCHES: Duration = Duration::from_secs(60);

/// Whose documents they are, or who passes them on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    ControlService,
    Member,
    /// Not permitted, or not yet.
    Visitor,
}

pub struct Book {
    pub vault: Arc<dyn Vault>,
    keys: RootKeys,
    pub me: Id,
    device: Secret,
    inner: Mutex<Inner>,
    /// Taken after `inner`, never before it.
    filter: Mutex<Filter>,
    changed: watch::Sender<u64>,
    /// Rooms to fetch from the control service, because a document did not fit what is known.
    wanted: Mutex<Wanted>,
    wants: Notify,
}

#[derive(Default)]
struct Wanted {
    rooms: BTreeSet<Id>,
    /// When each was fetched for this reason.
    fetched: BTreeMap<Id, Instant>,
}

struct Inner {
    /// `None` until the control service has given this device its address.
    rooms: Option<Rooms>,
    settings: Settings,
    hosting: Vec<Hosting>,
    access: Option<Access>,
    names: Names,
    /// What the control service says about others. Only for display and for how often to dial.
    online: BTreeMap<Id, BTreeSet<Id>>,
    /// Rooms that the control service has closed for this device.
    closed: BTreeSet<Id>,
}

impl Book {
    pub fn new(vault: Arc<dyn Vault>, loaded: Loaded, keys: RootKeys) -> Result<Self, StoreError> {
        let me = loaded.device.id();
        let damaged = |_| StoreError::Damaged("rooms.json".into());
        let rooms = loaded.rooms.map(|saved| Rooms::restore(&saved, keys, me));
        let book = Book {
            keys,
            me,
            device: loaded.device,
            inner: Mutex::new(Inner {
                rooms: rooms.transpose().map_err(damaged)?,
                settings: loaded.settings,
                hosting: Vec::new(),
                access: None,
                names: Names::default(),
                online: BTreeMap::new(),
                closed: BTreeSet::new(),
            }),
            vault,
            filter: Mutex::new(Filter::new()),
            changed: watch::Sender::new(0),
            wanted: Mutex::default(),
            wants: Notify::new(),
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

    pub fn ip(&self) -> Option<Ipv4Addr> {
        lock(&self.inner).rooms.as_ref().map(Rooms::ip)
    }

    pub fn address(&self) -> Option<Address> {
        lock(&self.inner).rooms.as_ref().map(|r| r.address().clone())
    }

    /// Takes the address that the control service gave this device, if it is one. It never changes again.
    pub fn registered(&self, address: Address) -> Result<(), Failure> {
        let mut inner = lock(&self.inner);
        if let Some(rooms) = &inner.rooms {
            if rooms.ip() != address.ip {
                warn!(
                    "the control service names {} as the address of this device: ignored",
                    address.ip
                );
            }
            return Ok(());
        }
        let rooms = Rooms::new(self.keys, self.me, address)?;
        self.vault.save_rooms(&rooms.save())?;
        inner.settings.registered = true;
        self.vault.save_settings(&inner.settings)?;
        inner.rooms = Some(rooms);
        self.apply(&mut inner);
        Ok(())
    }

    pub fn snapshot(&self) -> Option<Rooms> {
        lock(&self.inner).rooms.clone()
    }

    pub fn with_room<T>(&self, id: &Id, read: impl FnOnce(&Rooms, &Room) -> T) -> Option<T> {
        let inner = lock(&self.inner);
        let rooms = inner.rooms.as_ref()?;
        Some(read(rooms, rooms.room(id)?))
    }

    pub fn room_ids(&self) -> Vec<Id> {
        let inner = lock(&self.inner);
        inner.rooms.iter().flat_map(Rooms::rooms).map(Room::id).collect()
    }

    /// Changes the rooms as a whole or not at all, and stores them.
    pub fn update<T>(&self, change: impl FnOnce(&mut Rooms) -> Result<T, Refused>) -> Result<T, Refused> {
        let mut inner = lock(&self.inner);
        let mut copy = inner.rooms.clone().ok_or(Refused::UnknownRoom)?;
        let result = change(&mut copy)?;
        inner.rooms = Some(copy);
        self.save(&inner);
        self.apply(&mut inner);
        Ok(result)
    }

    /// Checks a document and, if it is new, stores and applies it.
    pub fn accept(&self, envelope: &Envelope, from: From) -> Result<Change, Refused> {
        let mut inner = lock(&self.inner);
        let rooms = inner.rooms.as_mut().ok_or(Refused::UnknownRoom)?;
        let result = match from {
            From::ControlService => rooms.accept_confirmed(envelope, unix_now()),
            From::Member | From::Visitor => rooms.accept(envelope, unix_now()),
        };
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
    /// ask the control service about `room`, but not for a visitor.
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
            self.wants.notify_one();
        }
    }

    fn knows(&self, room: &Id) -> bool {
        let inner = lock(&self.inner);
        inner.rooms.as_ref().is_some_and(|r| r.room(room).is_some())
    }

    /// Waits until rooms are to be fetched, each at most once in `BETWEEN_FETCHES`, and only while `may` allows it.
    pub async fn wanted(&self, may: impl Fn() -> bool) -> BTreeSet<Id> {
        const LOOK_AGAIN: Duration = Duration::from_secs(1);
        loop {
            let waiting = {
                let mut wanted = lock(&self.wanted);
                let Wanted { rooms, fetched } = &mut *wanted;
                fetched.retain(|_, at| at.elapsed() < BETWEEN_FETCHES);
                let due: BTreeSet<Id> = rooms
                    .iter()
                    .filter(|r| !fetched.contains_key(r))
                    .copied()
                    .collect();
                if !due.is_empty() && may() {
                    rooms.retain(|r| !due.contains(r));
                    fetched.extend(due.iter().map(|r| (*r, Instant::now())));
                    return due;
                }
                !rooms.is_empty()
            };
            if waiting {
                tokio::time::sleep(LOOK_AGAIN).await;
            } else {
                self.wants.notified().await;
            }
        }
    }

    fn save(&self, inner: &Inner) {
        if let Some(rooms) = &inner.rooms
            && let Err(e) = self.vault.save_rooms(&rooms.save())
        {
            error!("cannot store the rooms: {e}");
        }
    }

    /// Follows the clock: rooms expire.
    pub fn refresh(&self) {
        let mut inner = lock(&self.inner);
        let Some(rooms) = &inner.rooms else { return };
        if inner.access.as_ref() != Some(&rooms.access(unix_now())) {
            self.apply(&mut inner);
        }
    }

    fn apply(&self, inner: &mut Inner) {
        let now = now();
        if let Some(rooms) = &inner.rooms {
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
        }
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

    /// The rooms through which this device permits another one.
    pub fn shared_rooms(&self, id: &Id) -> Vec<Id> {
        let inner = lock(&self.inner);
        let peer = inner.access.as_ref().and_then(|a| a.peers.get(id));
        peer.map(|p| p.rooms.keys().copied().collect())
            .unwrap_or_default()
    }

    /// The relays that owners run: of the rooms shared with this device, or of all rooms that are on.
    pub fn own_relays(&self, with: Option<&Id>) -> Vec<RelayUrl> {
        let shared = with.map(|id| self.shared_rooms(id));
        let wanted = |r: &&Room| shared.as_ref().is_none_or(|rooms| rooms.contains(&r.id()));
        let inner = lock(&self.inner);
        let on = inner.rooms.iter().flat_map(Rooms::rooms).filter(|r| r.is_on());
        let mut relays: Vec<RelayUrl> = Vec::new();
        for url in on.filter(wanted).filter_map(Room::rules).flat_map(|r| &r.relays) {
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
        let known = inner.rooms.iter().flat_map(Rooms::rooms);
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
        inner.rooms.as_ref()?.lan_room(inner.settings.lan_room)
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

    pub fn set_online(&self, room: Id, ids: impl IntoIterator<Item = Id>) {
        if self.knows(&room) {
            let ids = ids.into_iter().take(MAX_MEMBERS).collect();
            lock(&self.inner).online.insert(room, ids);
        }
    }

    pub fn forget_online(&self) {
        lock(&self.inner).online.clear();
    }

    /// `None` if the control service has not said anything about the rooms.
    pub fn is_online(&self, id: &Id) -> Option<bool> {
        let inner = lock(&self.inner);
        (!inner.online.is_empty()).then(|| inner.online.values().any(|ids| ids.contains(id)))
    }

    pub fn set_closed(&self, room: Id, closed: bool) {
        if !self.knows(&room) {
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

/// The type is a stranger's text until it is checked.
fn kind(envelope: &Envelope) -> &str {
    match envelope.kind.as_str() {
        known @ ("registry" | "room" | "rules" | "members" | "invite" | "join") => known,
        _ => "unknown",
    }
}
