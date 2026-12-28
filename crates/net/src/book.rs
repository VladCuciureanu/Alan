//! What this device knows and has chosen, on disk and in the packet filter alike.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
    sync::Mutex,
    time::Instant,
};

use alan_core::{
    Id, Refused, Secret,
    dns::Names,
    envelope::Envelope,
    filter::{Filter, Hosted, Port},
    rooms::{Access, Change, Right, Room, Rooms},
};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, watch};
use tracing::{error, info, warn};

use crate::{
    store::{Loaded, Settings, Store, StoreError},
    util::{lock, now, unix_now},
};

/// Something that the user hosts for one room.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hosting {
    pub room: Id,
    pub label: String,
    pub ports: Vec<Port>,
}

pub struct Book {
    pub store: Store,
    pub alan: Id,
    pub me: Id,
    device: Secret,
    inner: Mutex<Inner>,
    /// Taken after `inner`, never before it.
    filter: Mutex<Filter>,
    changed: watch::Sender<u64>,
    /// Rooms to fetch from the control service, because a document did not fit what is known.
    wanted: Mutex<BTreeSet<Id>>,
    pub wants: Notify,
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
    pub fn new(loaded: Loaded, alan: Id) -> Result<Self, StoreError> {
        let me = loaded.device.id();
        let damaged = |_| StoreError::Damaged(loaded.store.rooms_file());
        let rooms = loaded.rooms.map(|saved| Rooms::restore(&saved, alan, me));
        let book = Book {
            alan,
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
            store: loaded.store,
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

    /// Takes the address that the control service gave this device. It never changes again.
    pub fn registered(&self, ip: Ipv4Addr) -> Result<(), StoreError> {
        let mut inner = lock(&self.inner);
        if let Some(rooms) = &inner.rooms {
            if rooms.ip() != ip {
                warn!("the control service names {ip} as the address of this device: ignored");
            }
            return Ok(());
        }
        let rooms = Rooms::new(self.alan, self.me, ip);
        self.store.save_rooms(&rooms.save())?;
        inner.settings.registered = true;
        self.store.save_settings(&inner.settings)?;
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
    pub fn accept(&self, envelope: &Envelope) -> Result<Change, Refused> {
        let mut inner = lock(&self.inner);
        let rooms = inner.rooms.as_mut().ok_or(Refused::UnknownRoom)?;
        let result = rooms.accept(envelope, unix_now());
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
    /// ask the control service.
    pub fn take(&self, envelope: &Envelope, room: Option<&Id>, from: &str) {
        match self.accept(envelope) {
            Ok(_) | Err(Refused::Older | Refused::Closed | Refused::Used | Refused::UnknownRoom) => {}
            Err(Refused::MissingRules | Refused::WaitsForRules | Refused::MissingInvite) => {
                room.inspect(|room| self.want(**room));
            }
            Err(e) => info!("refused a {} document from {from}: {e}", kind(envelope)),
        }
    }

    pub fn want(&self, room: Id) {
        if lock(&self.inner)
            .rooms
            .as_ref()
            .is_some_and(|r| r.room(&room).is_some())
        {
            lock(&self.wanted).insert(room);
            self.wants.notify_one();
        }
    }

    pub fn take_wanted(&self) -> BTreeSet<Id> {
        std::mem::take(&mut lock(&self.wanted))
    }

    fn save(&self, inner: &Inner) {
        if let Some(rooms) = &inner.rooms
            && let Err(e) = self.store.save_rooms(&rooms.save())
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
        self.store.save_settings(&settings)?;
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

    pub fn set_online(&self, room: Id, ids: BTreeSet<Id>) {
        lock(&self.inner).online.insert(room, ids);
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
        let mut inner = lock(&self.inner);
        match closed {
            true => inner.closed.insert(room),
            false => inner.closed.remove(&room),
        };
    }

    pub fn is_closed(&self, room: &Id) -> bool {
        lock(&self.inner).closed.contains(room)
    }

    /// The key with which this device signs for a room: the room key if it is here, else its own.
    pub fn signer(&self, room: &Id) -> Secret {
        match self.store.room_key(room) {
            Ok(Some(key)) => key,
            Ok(None) => self.device.clone(),
            Err(e) => {
                error!("cannot use the key of the room: {e}");
                self.device.clone()
            }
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
