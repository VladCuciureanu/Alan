//! What this device knows about its rooms, and which documents may change it.
//!
//! Deliver a room's documents in the order of `Room::documents`: each is checked against those before it.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    Id, Refused, Result, RoomSecret, Secret,
    addresses::{Addresses, Entry, address, first_free, home},
    desk::{Desk, open_hash},
    documents::{
        About, Invite, Join, MAX_LABEL, MAX_MEMBERS, MAX_RELAYS, MAX_SITES, Member, Members, RoomDoc, Rules,
        Site, Who, check_relay,
    },
    envelope::{Document, Envelope, Signed},
    sealed::{Kind, Parts},
    text::{self, check_display_name, check_name, check_visible, in_brackets, numbered, with_dash},
};

const DAY: u64 = 86_400;
/// The same for an invite by a plain member, which only an admin can close for everybody.
pub const MAX_VALIDITY_OF_MEMBERS_INVITE: u64 = 3 * DAY;
/// How far ahead a member list or an invite may expire.
pub const MAX_VALIDITY: u64 = 31 * DAY;
/// A join that no admin has written into the member list stops counting this long after its invite expired.
const JOIN_AFTER_EXPIRY: u64 = 31 * DAY;
/// How long an invite stays closed that this device knows only as closed: it cannot be valid for longer.
const KEEP_CLOSED: u64 = MAX_VALIDITY + DAY;

pub const MAX_ROOMS: usize = 64;
const MAX_LEFT: usize = 1000;
/// Open invites by one member, and by the room key or one admin.
pub const MAX_INVITES_OF_MEMBER: usize = 16;
pub const MAX_INVITES_OF_ADMIN: usize = 200;
const MAX_CLOSED_KEPT: usize = 4000;
/// Former secrets of a room that are kept in any case, for joins and invites that are still on their way.
pub(crate) const LAST_SECRETS: usize = 8;

/// All rooms of this device. Serialise it to store it; reading it back checks every signature again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rooms {
    /// The key of this device, which opens what is locked for it.
    #[serde(skip)]
    device: Secret,
    me: Id,
    /// In the order in which they were joined.
    rooms: Vec<Room>,
    /// The newest versions seen in rooms that this device has left, the oldest first.
    left: Vec<(Id, Seen)>,
    addresses: Addresses,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Room {
    id: Id,
    /// Its only front desk, for ever.
    desk: Desk,
    on: bool,
    seen: Seen,
    /// The current one first, as far as this device knows it.
    secrets: Vec<RoomSecret>,
    room: Option<Signed<RoomDoc>>,
    rules: Option<Signed<Rules>>,
    members: Option<Signed<Members>>,
    invites: BTreeMap<Id, OpenInvite>,
    /// Invites that were closed, and until when that has to be remembered.
    closed: BTreeMap<Id, u64>,
    /// A newer list by an admin, waiting for the versions before it.
    #[serde(skip)]
    held: Option<Signed<Members>>,
    /// Invites whose joins are not to be written into a list. Only in the copies that `without_joins` makes.
    #[serde(skip)]
    pub(crate) unwanted: BTreeSet<Id>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenInvite {
    invite: Signed<Invite>,
    /// The first join seen, and when.
    join: Option<(Signed<Join>, u64)>,
}

/// The newest version seen of each document. Nothing older is accepted, for ever.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Seen {
    room: Option<Mark>,
    rules: Option<Mark>,
    pub(crate) members: Option<Mark>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Mark {
    pub(crate) version: u64,
    /// Of the payload, as an `Id` only for its hexadecimal form.
    hash: Id,
}

impl Mark {
    fn of<T>(version: u64, doc: &Signed<T>) -> Self {
        let hash = Id::from_bytes(Sha256::digest(doc.envelope().payload.as_bytes()).into());
        Mark { version, hash }
    }

    /// Whether `new` replaces what was seen; `false` if it is the same document.
    fn replaced_by(seen: Option<Mark>, new: Mark, now: u64) -> Result<bool> {
        // Nobody can use up the versions: there is always a higher one a second later.
        if new.version > now {
            return Err(Refused::FutureVersion);
        }
        match seen {
            Some(seen) if new.version < seen.version => Err(Refused::Older),
            Some(seen) if new.version == seen.version && new.hash != seen.hash => Err(Refused::Conflict),
            Some(seen) => Ok(new.version > seen.version),
            None => Ok(true),
        }
    }
}

/// What an accepted document did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Change {
    /// False if the document was known already.
    pub changed: bool,
    /// A member list that skips versions was put aside: ask the front desk for the newest one.
    pub held: bool,
    pub warnings: Vec<Warning>,
}

/// Accepted, but somebody should look at it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
    /// On this device it has this address instead of that of its room, which another device has here already.
    AddressTaken { id: Id, ip: Ipv4Addr },
    /// An admin who may not invite added a device, and this one has not seen a join for it.
    AddedWithoutInvite { id: Id },
}

/// Something that the rules of a room give to its owner, its admins, or all members.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Right {
    Invite,
    Remove,
    Names,
    /// Sign member lists: write joins into them, renew them.
    SignMembers,
    /// The room key only.
    Rules,
}

/// A member as others should see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentMember {
    pub id: Id,
    /// Different from everybody else's here. Without a proper name, the start of the id.
    pub name: String,
    /// The address on this device, like every one that this module gives.
    pub ip: Ipv4Addr,
    pub only: Option<Vec<Id>>,
    pub machine: bool,
    pub admin: bool,
    /// Joined by an invite, and no admin has written it into the list yet.
    pub pending: bool,
    /// Another member's name looks the same: show part of the id as well.
    pub look_alike: bool,
}

/// A name in `.alan` as this device shows it, without the `.alan`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentSite {
    pub id: Uuid,
    pub device: Id,
    pub name: String,
    /// Such as `map.treehouse`.
    pub full: String,
}

/// Who may talk to this device now, and through which rooms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    pub me: Id,
    pub ip: Ipv4Addr,
    pub peers: BTreeMap<Id, PeerAccess>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerAccess {
    pub ip: Ipv4Addr,
    /// The rooms, and when their member lists expire.
    pub rooms: BTreeMap<Id, u64>,
}

impl Access {
    pub fn permits(&self, peer: &Id) -> bool {
        self.peers.contains_key(peer)
    }
}

impl Rooms {
    pub fn new(device: &Secret) -> Self {
        Rooms {
            device: device.clone(),
            me: device.id(),
            rooms: Vec::new(),
            left: Vec::new(),
            addresses: Addresses::default(),
        }
    }

    pub fn save(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("only keys that are strings")
    }

    /// Reads what `save` wrote. If this fails, do not start with an empty state without asking: the newest seen
    /// versions would be forgotten, and removed members could come back.
    pub fn restore(saved: &[u8], device: &Secret) -> Result<Self> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Stored {
            me: Id,
            rooms: Vec<Room>,
            left: Vec<(Id, Seen)>,
            addresses: Addresses,
        }
        let s: Stored = serde_json::from_slice(saved).map_err(|_| Refused::Damaged)?;
        let me = device.id();
        let consistent =
            s.me == me && s.rooms.iter().all(Room::is_consistent) && s.addresses.are_sound(home(&me));
        if !consistent {
            return Err(Refused::Damaged);
        }
        let mut rooms = Rooms {
            device: device.clone(),
            me,
            rooms: s.rooms,
            left: s.left,
            addresses: s.addresses,
        };
        rooms.settle_addresses();
        Ok(rooms)
    }

    pub fn me(&self) -> Id {
        self.me
    }

    /// This device's own address, which never changes: on this device, whoever clashes with it gives way.
    pub fn ip(&self) -> Ipv4Addr {
        home(&self.me)
    }

    /// Under which address a device is known here.
    fn ip_of(&self, id: &Id) -> Option<Ipv4Addr> {
        match *id == self.me {
            true => Some(self.ip()),
            false => self.addresses.get(id),
        }
    }

    /// In the order in which they were joined.
    pub fn rooms(&self) -> impl Iterator<Item = &Room> {
        self.rooms.iter()
    }

    pub fn room(&self, id: &Id) -> Option<&Room> {
        self.rooms.iter().find(|r| r.id == *id)
    }

    fn position(&self, id: &Id) -> Result<usize> {
        self.rooms
            .iter()
            .position(|r| r.id == *id)
            .ok_or(Refused::UnknownRoom)
    }

    /// Starts to accept documents of a room, switched on. Only for rooms that the user created or has a code for.
    pub fn add_room(&mut self, id: Id, desk: Desk) -> Result<()> {
        if let Some(known) = self.room(&id) {
            return (known.desk.id == desk.id).then_some(()).ok_or(Refused::OtherDesk);
        }
        if self.rooms.len() >= MAX_ROOMS {
            return Err(Refused::Limit);
        }
        let left = self.left.iter().position(|(left, _)| *left == id);
        let seen = left.map(|at| self.left.remove(at).1).unwrap_or_default();
        self.rooms.push(Room {
            id,
            desk,
            on: true,
            seen,
            secrets: Vec::new(),
            room: None,
            rules: None,
            members: None,
            invites: BTreeMap::new(),
            closed: BTreeMap::new(),
            held: None,
            unwanted: BTreeSet::new(),
        });
        Ok(())
    }

    /// Takes a secret that came with an invite, for as long as something is sealed with it.
    pub fn know_secret(&mut self, secret: RoomSecret) -> Result<()> {
        let at = self.position(&secret.room())?;
        let room = &mut self.rooms[at];
        if room.secret(&secret.id()).is_none() {
            room.secrets.push(secret);
        }
        room.learn(&self.device);
        Ok(())
    }

    /// Forgets a room, except for the newest versions seen.
    pub fn leave(&mut self, id: &Id) -> Result<()> {
        let room = self.rooms.remove(self.position(id)?);
        if self.left.len() >= MAX_LEFT {
            self.left.remove(0);
        }
        self.left.push((room.id, room.seen));
        self.settle_addresses();
        Ok(())
    }

    /// Gives everybody in a room an address on this device.
    fn settle_addresses(&mut self) -> Vec<Warning> {
        let entries: Vec<Entry> = self
            .rooms
            .iter()
            .flat_map(Room::entries)
            .filter(|e| e.id != self.me)
            .collect();
        let moved = self.addresses.settle(self.ip(), &entries);
        let warning = |(id, ip)| Warning::AddressTaken { id, ip };
        moved.into_iter().map(warning).collect()
    }

    /// A copy in which the builders leave out those joins, and close their invites.
    pub fn without_joins(&self, room: &Id, invites: BTreeSet<Id>) -> Self {
        let mut copy = self.clone();
        if let Some(room) = copy.rooms.iter_mut().find(|r| r.id == *room) {
            room.unwanted = invites;
        }
        copy
    }

    /// Stops an invite on this device only. A member who is no admin can do no more, besides asking the front
    /// desk to delete it.
    pub fn forget_invite(&mut self, room: &Id, invite: &Id, now: u64) -> Result<()> {
        let at = self.position(room)?;
        let room = &mut self.rooms[at];
        let open = room.invites.get(invite).ok_or(Refused::MissingInvite)?;
        let end = open.end(room.member_list());
        room.closed.insert(*invite, end);
        self.tidy(at, now);
        self.settle_addresses();
        Ok(())
    }

    pub fn switch(&mut self, id: &Id, on: bool) -> Result<()> {
        let at = self.position(id)?;
        self.rooms[at].on = on;
        Ok(())
    }

    /// Checks a document and applies it. On an error nothing has changed.
    pub fn accept(&mut self, envelope: &Envelope, now: u64) -> Result<Change> {
        self.accept_from(envelope, now, false)
    }

    /// The same for a document from the front desk. It has seen every version of a member list, and compared
    /// each with the one before.
    pub fn accept_confirmed(&mut self, envelope: &Envelope, now: u64) -> Result<Change> {
        self.accept_from(envelope, now, true)
    }

    fn accept_from(&mut self, envelope: &Envelope, now: u64, confirmed: bool) -> Result<Change> {
        let mut change = self.apply(envelope, now, confirmed)?;
        if change.changed {
            change.warnings.extend(self.settle_addresses());
        }
        Ok(change)
    }

    fn apply(&mut self, envelope: &Envelope, now: u64, confirmed: bool) -> Result<Change> {
        match envelope.open()? {
            Document::Registry(_) | Document::Pass(_) => Err(Refused::UnknownType),
            Document::Room(doc) => {
                let at = self.position(&doc.content().room)?;
                let room = &mut self.rooms[at];
                let mark = Mark::of(doc.content().version, &doc);
                let changed = Mark::replaced_by(room.seen.room, mark, now)?;
                room.seen.room = Some(mark);
                let missing = room.room.replace(doc).is_none();
                Ok(Change::only(changed || missing))
            }
            Document::Rules(doc) => {
                let at = self.position(&doc.content().room)?;
                let room = &mut self.rooms[at];
                let mark = Mark::of(doc.content().version, &doc);
                let changed = Mark::replaced_by(room.seen.rules, mark, now)?;
                room.seen.rules = Some(mark);
                let missing = room.rules.replace(doc).is_none();
                self.tidy(at, now);
                Ok(Change::only(changed || missing))
            }
            Document::Members(doc) => self.accept_members(doc, now, confirmed),
            Document::Invite(doc) => self.accept_invite(doc, now),
            Document::Join(doc) => self.accept_join(doc, now),
        }
    }

    fn accept_members(&mut self, doc: Signed<Members>, now: u64, confirmed: bool) -> Result<Change> {
        let new = doc.content();
        let at = self.position(&new.room)?;
        let room = &self.rooms[at];
        let (Some(_), Some(rules)) = (&room.room, room.rules()) else {
            return Err(Refused::MissingRules);
        };
        let mark = Mark::of(new.version, &doc);
        if !Mark::replaced_by(room.seen.members, mark, now)? && room.members.is_some() {
            return Ok(Change::only(false));
        }
        if new.rules > rules.version {
            return Err(Refused::WaitsForRules);
        }
        if room.member_list().is_some_and(|old| new.rules < old.rules) {
            return Err(Refused::OlderRules);
        }
        if new.expires > now.saturating_add(MAX_VALIDITY) {
            return Err(Refused::TooFarAhead);
        }
        let next = room.member_list().filter(|old| new.version == old.version + 1);
        if next.is_some_and(|old| moves_somebody(old, new)) {
            return Err(Refused::NotAllowed);
        }
        let mut warnings = Vec::new();
        let mut hold = false;
        if *doc.by() != room.id {
            room.check_admins_list(&doc)?;
            match next {
                Some(old) => room.check_changes(old, &doc, &mut warnings)?,
                None => hold = !confirmed,
            }
        }
        if next.is_some_and(|old| shuts_somebody_out(old, new) && new.secret == old.secret) {
            return Err(Refused::SameSecret);
        }
        let room = &mut self.rooms[at];
        if hold {
            // Of several, the one that is the first to be confirmed by those in between.
            let sooner = |held: &Signed<Members>| held.content().version < new.version;
            if !room.held.as_ref().is_some_and(sooner) {
                room.held = Some(doc);
            }
            return Ok(Change {
                held: true,
                ..Change::only(false)
            });
        }

        for invite in &new.closed_invites {
            let end = room.invites.get(invite).map(|open| open.end(Some(new)));
            let end = end.unwrap_or(now.saturating_add(KEEP_CLOSED));
            room.closed.entry(*invite).or_insert(end);
        }
        room.seen.members = Some(mark);
        room.members = Some(doc);
        self.tidy(at, now);
        if let Some(held) = self.rooms[at].held.take()
            && let Ok(change) = self.accept_members(held, now, false)
        {
            warnings.extend(change.warnings);
        }
        Ok(Change {
            warnings,
            ..Change::only(true)
        })
    }

    fn accept_invite(&mut self, doc: Signed<Invite>, now: u64) -> Result<Change> {
        let new = doc.content();
        let at = self.position(&new.room)?;
        self.tidy(at, now);
        let room = &self.rooms[at];
        if room.rules.is_none() || room.members.is_none() {
            return Err(Refused::MissingRules);
        }
        if room.closed.contains_key(&new.invite) {
            return Err(Refused::Closed);
        }
        if let Some(known) = room.invites.get(&new.invite) {
            let same = known.invite.envelope().payload == doc.envelope().payload;
            return same.then_some(Change::only(false)).ok_or(Refused::Conflict);
        }
        if !self.may(room, doc.by(), Right::Invite) {
            return Err(Refused::NotAllowed);
        }
        if now >= new.expires {
            return Err(Refused::Expired);
        }
        let admin = self.may(room, doc.by(), Right::SignMembers);
        let (validity, limit) = match admin {
            true => (MAX_VALIDITY, MAX_INVITES_OF_ADMIN),
            false => (MAX_VALIDITY_OF_MEMBERS_INVITE, MAX_INVITES_OF_MEMBER),
        };
        if new.expires > now.saturating_add(validity) {
            return Err(Refused::TooFarAhead);
        }
        let open = room
            .invites
            .values()
            .filter(|i| i.invite.by() == doc.by())
            .count();
        if open >= limit {
            return Err(Refused::Limit);
        }
        let invite = OpenInvite {
            invite: doc.clone(),
            join: None,
        };
        self.rooms[at].invites.insert(new.invite, invite);
        Ok(Change::only(true))
    }

    fn accept_join(&mut self, doc: Signed<Join>, now: u64) -> Result<Change> {
        let new = doc.content().clone();
        let at = self.position(&new.room)?;
        let room = &self.rooms[at];
        if room.closed.contains_key(&new.invite) {
            return Err(Refused::Closed);
        }
        let known = room.invites.get(&new.invite).ok_or(Refused::MissingInvite)?;
        if let Some((join, _)) = &known.join {
            let same = join.envelope().payload == doc.envelope().payload;
            return same.then_some(Change::only(false)).ok_or(Refused::Used);
        }
        if now >= known.invite.content().expires {
            return Err(Refused::Expired);
        }
        let list = room.members.as_ref().ok_or(Refused::MissingRules)?.content();
        if list.removed.contains(&new.id) {
            return Err(Refused::Removed);
        }
        // Otherwise a member could use up invite after invite.
        if room.entries().any(|e| e.id == new.id) {
            return Err(Refused::AlreadyIn);
        }
        if room.entries().count() >= MAX_MEMBERS {
            return Err(Refused::Full);
        }
        if let Some(open) = self.rooms[at].invites.get_mut(&new.invite) {
            open.join = Some((doc, now));
        }
        Ok(Change::only(true))
    }

    /// Drops invites and joins that no longer count.
    fn tidy(&mut self, at: usize, now: u64) {
        let room = &self.rooms[at];
        let counts = |(key, open): (&Id, &OpenInvite)| {
            let list = room.members.as_ref().map(Signed::content);
            let joined = open.join.as_ref().map(|(j, _)| j.content().id);
            let gone = |id: Id| list.is_some_and(|l| l.removed.contains(&id));
            now < open.end(None)
                && !room.closed.contains_key(key)
                && self.may(room, open.invite.by(), Right::Invite)
                && !joined.is_some_and(gone)
        };
        let keep: BTreeSet<Id> = room
            .invites
            .iter()
            .filter(|i| counts(*i))
            .map(|(k, _)| *k)
            .collect();
        let room = &mut self.rooms[at];
        room.invites.retain(|k, _| keep.contains(k));

        room.closed.retain(|_, end| now < *end);
        while room.closed.len() > MAX_CLOSED_KEPT {
            let first = room.closed.iter().min_by_key(|(_, end)| **end).map(|(k, _)| *k);
            first.map(|k| room.closed.remove(&k));
        }
        room.learn(&self.device);
    }

    /// Whether this key may do something in a room, by its current rules and member list.
    pub fn may(&self, room: &Room, id: &Id, right: Right) -> bool {
        if *id == room.id {
            return true;
        }
        let (Some(rules), Some(list)) = (room.rules(), room.member_list()) else {
            return false;
        };
        let who = match right {
            Right::Invite => rules.invite,
            Right::Remove => rules.remove,
            Right::Names => rules.names_by,
            Right::SignMembers => Who::Admins,
            Right::Rules => Who::Owner,
        };
        let admin = rules.admins.contains(id);
        // Removals and names are changes to the member list, which only admins can sign.
        let enough = match who {
            Who::Owner => false,
            Who::Members if right == Right::Invite => true,
            Who::Members | Who::Admins => admin,
        };
        enough && list.get(id).is_some()
    }

    /// Everybody who belongs to a room, whether it is alive or not: listed or joined.
    pub fn members(&self, room: &Room) -> Vec<CurrentMember> {
        let listed = room.member_list().map_or(&[][..], |l| &l.members);
        let member = |id: &Id, name: Option<String>, only: Option<Vec<Id>>, machine, pending: bool| {
            Some(CurrentMember {
                id: *id,
                name: name.unwrap_or_else(|| id.to_string()[..8].into()),
                ip: self.ip_of(id)?,
                only,
                machine,
                admin: !pending && room.rules().is_some_and(|r| r.admins.contains(id)),
                pending,
                look_alike: false,
            })
        };
        let listed = listed
            .iter()
            .map(|m| member(&m.id, room.name_of(m), m.only.clone(), m.machine, false));
        let joined = room
            .joined()
            .map(|j| member(&j.id, room.name_in(j), None, j.machine, true));
        let mut all: Vec<_> = listed.chain(joined).flatten().collect();

        // Equal names get numbers, which says enough.
        let mut looks: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
        for m in &all {
            looks.entry(text::look(&m.name)).or_default().insert(&m.name);
        }
        let alike: Vec<bool> = all
            .iter()
            .map(|m| looks[&text::look(&m.name)].len() > 1)
            .collect();
        let names: Vec<String> = all.iter().map(|m| m.name.clone()).collect();
        let names = numbered(&names, in_brackets);
        for ((m, look_alike), name) in all.iter_mut().zip(alike).zip(names) {
            (m.look_alike, m.name) = (look_alike, name);
        }
        all
    }

    fn names_of_rooms(&self, with: fn(&str, usize) -> String) -> Vec<String> {
        let names: Vec<String> = self.rooms.iter().map(Room::name).collect();
        numbered(&names, with)
    }

    /// What this device calls a room: of two with the same name, the later one gets a number.
    pub fn name_of(&self, room: &Room) -> String {
        let at = self.rooms.iter().position(|r| r.id == room.id);
        let shown = at.map(|at| self.names_of_rooms(in_brackets).swap_remove(at));
        shown.unwrap_or_else(|| room.name())
    }

    /// The names of all rooms, whether a room is on or not: a switch must not change what a name stands for.
    pub fn sites(&self) -> BTreeMap<Id, Vec<CurrentSite>> {
        let rooms = self.names_of_rooms(with_dash);
        let mut all = BTreeMap::new();
        for (room, room_name) in self.rooms.iter().zip(rooms) {
            let sites = room.sites();
            let names: Vec<String> = sites.iter().map(|s| s.name.clone()).collect();
            let shown = sites.iter().zip(numbered(&names, with_dash));
            let shown = shown.map(|(site, name)| CurrentSite {
                id: site.id,
                device: site.device,
                full: format!("{name}.{room_name}"),
                name,
            });
            all.insert(room.id, shown.collect::<Vec<_>>());
        }
        all
    }

    /// The address that each member has without anybody's doing, made from the own name, such as `vlad.treehouse`.
    ///
    /// The sites of a room come first, then its members in the order of the list. So nobody who joins can take the
    /// address of somebody who is there.
    pub fn own_names(&self) -> BTreeMap<Id, BTreeMap<Id, String>> {
        let rooms = self.names_of_rooms(with_dash);
        let sites = self.sites();
        let of_room = |(room, room_name): (&Room, String)| {
            let sites = &sites[&room.id()];
            let mut used: BTreeSet<String> = sites.iter().map(|s| s.name.clone()).collect();
            let listed = room.member_list().map_or(&[][..], |l| &l.members);
            let listed = listed.iter().map(|m| (m.id, room.name_of(m)));
            let joined = room.joined().map(|j| (j.id, room.name_in(j)));
            let mut names: BTreeMap<Id, String> = BTreeMap::new();
            for (id, name) in listed.chain(joined) {
                let Some(slug) = name.and_then(|n| text::slug(&n)) else {
                    continue;
                };
                if names.contains_key(&id) {
                    continue;
                }
                let is_there = sites.iter().any(|s| s.device == id && s.name == slug);
                let name = if is_there {
                    slug
                } else {
                    text::first_unused(&slug, &used)
                };
                names.insert(id, format!("{name}.{room_name}"));
                used.insert(name);
            }
            (room.id(), names)
        };
        self.rooms.iter().zip(rooms).map(of_room).collect()
    }

    /// Who may talk to this device: through a room that is alive and switched on, whose current members both are,
    /// and where neither `only` forbids it.
    pub fn access(&self, now: u64) -> Access {
        let mut peers: BTreeMap<Id, PeerAccess> = BTreeMap::new();
        for room in self.rooms.iter().filter(|r| r.on && r.is_alive(now)) {
            let expires = room.expires().unwrap_or(0);
            let members = self.members(room);
            let Some(me) = members.iter().find(|m| m.id == self.me) else {
                continue;
            };
            let admits =
                |a: &CurrentMember, b: &CurrentMember| a.only.as_ref().is_none_or(|o| o.contains(&b.id));
            let permitted = |m: &&CurrentMember| m.id != me.id && admits(me, m) && admits(m, me);
            for m in members.iter().filter(permitted) {
                let new = || PeerAccess {
                    ip: m.ip,
                    rooms: BTreeMap::new(),
                };
                let peer = peers.entry(m.id).or_insert_with(new);
                peer.rooms.insert(room.id, expires);
            }
        }
        Access {
            me: self.me,
            ip: self.ip(),
            peers,
        }
    }

    /// The room for LAN games: the user's choice if it is on, and without one the only room that is on.
    pub fn lan_room(&self, choice: LanRoom) -> Option<Id> {
        let mut on = self.rooms.iter().filter(|r| r.on).map(|r| r.id);
        match choice {
            LanRoom::Automatic => on.next().filter(|_| on.next().is_none()),
            LanRoom::Nobody => None,
            LanRoom::Room(id) => on.find(|r| *r == id),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LanRoom {
    #[default]
    Automatic,
    Nobody,
    Room(Id),
}

impl Change {
    fn only(changed: bool) -> Self {
        Change {
            changed,
            ..Change::default()
        }
    }
}

impl OpenInvite {
    /// When this stops counting. A join that is not in `list` counts for longer than its invite.
    fn end(&self, list: Option<&Members>) -> u64 {
        let expires = self.invite.content().expires;
        let pending =
            |(join, _): &(Signed<Join>, u64)| list.is_none_or(|l| l.get(&join.content().id).is_none());
        match self.join.as_ref().is_some_and(pending) {
            true => expires + JOIN_AFTER_EXPIRY,
            false => expires,
        }
    }
}

impl Room {
    pub fn id(&self) -> Id {
        self.id
    }

    /// Whether the user has it switched on.
    pub fn is_on(&self) -> bool {
        self.on
    }

    pub fn created_by(&self) -> Option<Id> {
        self.room.as_ref().map(|r| r.content().created_by)
    }

    pub(crate) fn room_doc(&self) -> Option<&RoomDoc> {
        self.room.as_ref().map(Signed::content)
    }

    pub fn rules(&self) -> Option<&Rules> {
        self.rules.as_ref().map(Signed::content)
    }

    pub fn member_list(&self) -> Option<&Members> {
        self.members.as_ref().map(Signed::content)
    }

    pub fn desk(&self) -> &Desk {
        &self.desk
    }

    pub(crate) fn secrets(&self) -> &[RoomSecret] {
        &self.secrets
    }

    fn secret(&self, id: &Id) -> Option<&RoomSecret> {
        self.secrets.iter().find(|s| s.id() == *id)
    }

    /// The one that seals what is new, if this device has it.
    pub fn current_secret(&self) -> Option<&RoomSecret> {
        self.secret(&self.member_list()?.secret)
    }

    /// Those that `older` of the current list holds.
    pub(crate) fn older_secrets(&self) -> Vec<RoomSecret> {
        let older = self.member_list().and_then(|l| l.older.as_ref());
        let older: Option<Vec<Id>> = older.and_then(|text| self.open(Kind::Older, None, text));
        let secret = |bytes: Id| RoomSecret::new(self.id, *bytes.as_bytes());
        older.into_iter().flatten().map(secret).collect()
    }

    /// Opens something that a member sealed for this room.
    pub fn open<T: DeserializeOwned>(&self, kind: Kind, about: Option<&Id>, text: &str) -> Option<T> {
        self.secrets.iter().find_map(|s| s.open(kind, about, text))
    }

    /// Whether something is sealed with this secret in the documents that count now.
    pub(crate) fn needs(&self, secret: &Id) -> bool {
        let list = self.member_list();
        let names = list.into_iter().flat_map(|l| &l.members).map(|m| &m.name);
        let sites = list.and_then(|l| l.sites.as_ref());
        let invites = self.invites.values();
        let labels = invites.filter_map(|i| i.invite.content().label.as_ref());
        let joins = self.invites.values().filter_map(|i| i.join.as_ref());
        let joins = joins.map(|(j, _)| &j.content().name);
        let about = self.rules().map(|r| &r.about);
        let mut texts = about
            .into_iter()
            .chain(sites)
            .chain(names)
            .chain(labels)
            .chain(joins);
        texts.any(|text| Parts::read(text).is_some_and(|p| p.is_of(secret)))
    }

    /// Finds the secrets that this device can have, and forgets those that open nothing any more.
    fn learn(&mut self, device: &Secret) {
        let Some(list) = self.member_list() else { return };
        let current = list.secret;
        if self.secret(&current).is_none() {
            let mine = list.get(&device.id());
            let found = mine.and_then(|m| device.unlock(&self.id, &current, &m.lock));
            self.secrets.extend(found);
        }
        let older = self.older_secrets();
        for secret in &older {
            if self.secret(&secret.id()).is_none() {
                self.secrets.push(secret.clone());
            }
        }
        let known = std::mem::take(&mut self.secrets);
        let (first, others): (Vec<_>, Vec<_>) = known.into_iter().partition(|s| s.id() == current);
        let has_current = !first.is_empty();
        let keep = |s: &RoomSecret| !has_current || older.contains(s) || self.needs(&s.id());
        let others: Vec<_> = others.into_iter().filter(keep).collect();
        self.secrets = first.into_iter().chain(others).collect();
    }

    fn about(&self) -> Option<About> {
        self.open(Kind::About, None, &self.rules()?.about)
    }

    /// `room` if it has no proper name.
    pub fn name(&self) -> String {
        let name = self.about().map(|a| a.name);
        name.filter(|n| check_name(n).is_ok())
            .unwrap_or_else(|| "room".into())
    }

    /// What the rules say about the room, to be changed.
    pub(crate) fn about_or_default(&self) -> About {
        let name = self.name();
        let relays = self.relays();
        let more = self.about().unwrap_or_default().more;
        About { name, relays, more }
    }

    /// The relays that its owner runs.
    pub fn relays(&self) -> Vec<String> {
        let mut relays = self.about().unwrap_or_default().relays;
        relays.retain(|r| check_relay(r).is_ok());
        relays.truncate(MAX_RELAYS);
        relays
    }

    /// Those that make sense, in the order of the list.
    pub(crate) fn sites(&self) -> Vec<Site> {
        let Some(list) = self.member_list() else {
            return vec![];
        };
        let text = list.sites.as_ref();
        let sites: Vec<Site> = text
            .and_then(|t| self.open(Kind::Sites, None, t))
            .unwrap_or_default();
        let mut ids = BTreeSet::new();
        let good =
            |s: &Site| check_name(&s.name).is_ok() && list.get(&s.device).is_some() && ids.insert(s.id);
        sites.into_iter().take(MAX_SITES).filter(good).collect()
    }

    fn name_of(&self, member: &Member) -> Option<String> {
        let name = self.open(Kind::Name, Some(&member.id), &member.name);
        name.filter(|n: &String| check_display_name(n).is_ok())
    }

    pub(crate) fn name_in(&self, join: &Join) -> Option<String> {
        let name = self.open(Kind::JoinName, Some(&join.id), &join.name);
        name.filter(|n: &String| check_display_name(n).is_ok())
    }

    /// Empty if it has none.
    pub fn label_of(&self, invite: &Invite) -> String {
        let label = invite.label.as_ref();
        let label: Option<String> = label.and_then(|l| self.open(Kind::Label, Some(&invite.invite), l));
        label
            .filter(|l| check_visible(l, MAX_LABEL).is_ok())
            .unwrap_or_default()
    }

    /// For the front desk: which room, rules and members documents this device has, 0 for none.
    pub fn versions(&self) -> [u64; 3] {
        let room = self.room_doc().map(|r| r.version);
        let rules = self.rules().map(|r| r.version);
        let members = self.member_list().map(|m| m.version);
        [room, rules, members].map(Option::unwrap_or_default)
    }

    /// For the front desk: which invites and joins this device knows.
    pub fn open_hash(&self) -> Id {
        let joined = |i: &OpenInvite| i.join.as_ref().map(|(j, _)| j.content().id);
        open_hash(self.invites.iter().map(|(key, i)| (*key, joined(i))))
    }

    pub fn expires(&self) -> Option<u64> {
        self.member_list().map(|m| m.expires)
    }

    /// Nobody is allowed in a dead room.
    pub fn is_alive(&self, now: u64) -> bool {
        self.room.is_some() && self.rules.is_some() && self.expires().is_some_and(|e| now < e)
    }

    /// Invites that are still open, with the join that was made with each.
    pub fn invites(&self) -> impl Iterator<Item = (&Signed<Invite>, Option<&Signed<Join>>)> {
        self.invites
            .values()
            .map(|i| (&i.invite, i.join.as_ref().map(|(j, _)| j)))
    }

    /// Everything that another member needs, in the order in which it can be accepted.
    pub fn documents(&self) -> Vec<Envelope> {
        let room = self.room.iter().map(|d| d.envelope());
        let rules = self.rules.iter().map(|d| d.envelope());
        let members = self.members.iter().map(|d| d.envelope());
        let invites = self.invites.values().map(|i| i.invite.envelope());
        let joins = self
            .invites
            .values()
            .filter_map(|i| i.join.as_ref())
            .map(|(j, _)| j.envelope());
        let all = room.chain(rules).chain(members).chain(invites).chain(joins);
        all.cloned().collect()
    }

    pub(crate) fn seen_members(&self) -> u64 {
        self.seen.members.map_or(0, |m| m.version)
    }

    pub(crate) fn seen_rules(&self) -> u64 {
        self.seen.rules.map_or(0, |m| m.version)
    }

    pub(crate) fn seen_room(&self) -> u64 {
        self.seen.room.map_or(0, |m| m.version)
    }

    /// `None` if it is open, or closed so long ago that nobody can join with it.
    pub(crate) fn closed_until(&self, invite: &Id) -> Option<u64> {
        self.closed.get(invite).copied()
    }

    /// The joins that count and are not written into the list, in the order in which they were seen.
    pub fn joined(&self) -> impl Iterator<Item = &Join> {
        let list = self.member_list();
        let mut joins: Vec<_> = self.invites.values().filter_map(|i| i.join.as_ref()).collect();
        joins.sort_by_key(|(j, seen)| (*seen, j.content().id));
        let free = MAX_MEMBERS - list.map_or(0, |l| l.members.len());
        let mut ids = BTreeSet::new();
        joins
            .into_iter()
            .map(|(j, _)| j.content())
            .filter(move |j| {
                let listed = list.is_none_or(|l| l.get(&j.id).is_some() || l.removed.contains(&j.id));
                !listed && ids.insert(j.id)
            })
            .take(free)
    }

    /// The invite that a device joined with, and who signed it.
    pub(crate) fn invited_by(&self, id: &Id) -> Option<&Id> {
        let joined = |i: &&OpenInvite| i.join.as_ref().is_some_and(|(j, _)| j.content().id == *id);
        self.invites.values().find(joined).map(|i| i.invite.by())
    }

    /// Who has only joined has the address that the next list would give them.
    fn entries(&self) -> impl Iterator<Item = Entry> {
        let listed = self.member_list().map_or(&[][..], |l| &l.members);
        let entry = |id, ip, listed| Entry { id, ip, listed };
        let mut all: Vec<Entry> = listed.iter().map(|m| entry(m.id, m.ip(), true)).collect();
        let mut taken: BTreeSet<Ipv4Addr> = all.iter().map(|e| e.ip).collect();
        for Join { id, .. } in self.joined() {
            if let Some(n) = first_free(id, &taken) {
                taken.insert(address(id, n));
                all.push(entry(*id, address(id, n), false));
            }
        }
        all.into_iter()
    }

    /// Checks a member list that the room key did not sign, without knowing the versions in between. Its signature
    /// and version are checked already.
    fn check_admins_list(&self, doc: &Signed<Members>) -> Result<()> {
        let (new, signer) = (doc.content(), doc.by());
        let rules = self.rules().ok_or(Refused::MissingRules)?;
        let old = self.member_list();
        let was_removed = |id: &Id| old.is_some_and(|o| o.removed.contains(id));
        // An admin who was removed cannot put themselves back.
        if !rules.admins.contains(signer) || new.get(signer).is_none() || was_removed(signer) {
            return Err(Refused::NotAllowed);
        }

        let protected = |id: &Id| Some(*id) == self.created_by() || rules.admins.contains(id);
        if new.removed.iter().any(|id| protected(id) && !was_removed(id)) {
            return Err(Refused::Protected);
        }
        let Some(old) = old else {
            return Ok(());
        };
        for before in &old.members {
            if protected(&before.id) && new.get(&before.id).is_none() {
                return Err(Refused::Protected);
            }
        }
        Ok(())
    }

    /// The rest compares with the version just before.
    fn check_changes(&self, old: &Members, doc: &Signed<Members>, warnings: &mut Vec<Warning>) -> Result<()> {
        let (new, signer) = (doc.content(), doc.by());
        let rules = self.rules().ok_or(Refused::MissingRules)?;
        let protected = |id: &Id| Some(*id) == self.created_by() || rules.admins.contains(id);
        let was_removed = |id: &Id| old.removed.contains(id);
        let may_remove = rules.remove != Who::Owner;
        for before in &old.members {
            let Some(after) = new.get(&before.id) else {
                if !may_remove {
                    return Err(Refused::NotAllowed);
                }
                continue;
            };
            let mut expected = before.clone();
            keep_members(&mut expected, new);
            // Nobody can tell whether a lock is good, or what a later Alan has added.
            expected.lock.clone_from(&after.lock);
            expected.more.clone_from(&after.more);
            let own = before.id == *signer;
            let allowed = *after == expected
                || own
                || (may_remove && !protected(&before.id) && after.name == expected.name);
            if !allowed {
                return Err(Refused::NotAllowed);
            }
        }
        let newly_removed = new.removed.iter().any(|id| !was_removed(id));
        let readmitted = old.removed.iter().any(|id| !new.removed.contains(id));
        if (newly_removed || readmitted) && !may_remove {
            return Err(Refused::NotAllowed);
        }
        if rules.names_by == Who::Owner && old.sites != new.sites {
            return Err(Refused::NotAllowed);
        }
        if rules.invite == Who::Owner {
            let known: BTreeSet<Id> = self.entries().map(|e| e.id).collect();
            let added = new.members.iter().filter(|m| !known.contains(&m.id));
            warnings.extend(added.map(|m| Warning::AddedWithoutInvite { id: m.id }));
        }
        Ok(())
    }

    fn is_consistent(&self) -> bool {
        let same = |seen: Option<Mark>, held: Option<Mark>| held.is_none() || seen == held;
        let room = self.room.as_ref();
        let rules = self.rules.as_ref();
        let members = self.members.as_ref();
        same(self.seen.room, room.map(|d| Mark::of(d.content().version, d)))
            && same(self.seen.rules, rules.map(|d| Mark::of(d.content().version, d)))
            && same(
                self.seen.members,
                members.map(|d| Mark::of(d.content().version, d)),
            )
            && room.is_none_or(|d| d.content().room == self.id)
            && self.secrets.iter().all(|s| s.room() == self.id)
            && rules.is_none_or(|d| d.content().room == self.id)
            && members.is_none_or(|d| d.content().room == self.id)
            && self.invites.iter().all(|(key, open)| {
                let invite = open.invite.content();
                let join = open.join.as_ref().map(|(j, _)| j.content());
                invite.room == self.id
                    && invite.invite == *key
                    && join.is_none_or(|j| j.room == self.id && j.invite == *key)
            })
    }
}

/// Nobody's address in a room changes while they are in it, whoever signs. A list that skips versions cannot be compared:
/// somebody may have been away in between.
fn moves_somebody(old: &Members, new: &Members) -> bool {
    let moved = |m: &Member| new.get(&m.id).is_some_and(|now| now.ip_n != m.ip_n);
    old.members.iter().any(moved)
}

/// Whether somebody who could read the room until now may not read it any more.
fn shuts_somebody_out(old: &Members, new: &Members) -> bool {
    let gone = |m: &Member| new.get(&m.id).is_none();
    old.members.iter().any(gone) || new.removed.iter().any(|id| !old.removed.contains(id))
}

/// Takes those out of `only` who are not in the list.
pub(crate) fn keep_members(member: &mut Member, list: &Members) {
    if let Some(only) = &mut member.only {
        only.retain(|id| list.get(id).is_some());
    }
}
