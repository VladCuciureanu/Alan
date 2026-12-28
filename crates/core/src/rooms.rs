//! What this device knows about its rooms, and which documents may change it.
//!
//! Deliver a room's documents in the order of `Room::documents`: each is checked against those before it.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    Id, Refused, Result,
    addresses::Addresses,
    documents::{Invite, Join, MAX_MEMBERS, Member, Members, NameEntry, Registry, RoomDoc, Rules, Who},
    envelope::{Document, Envelope, Signed},
    text,
};

const DAY: u64 = 86_400;
/// The same for an invite by a plain member, which only an admin can close for everybody.
pub const MAX_VALIDITY_OF_MEMBERS_INVITE: u64 = 3 * DAY;
/// How far ahead a member list or an invite may expire.
pub const MAX_VALIDITY: u64 = 31 * DAY;
/// A join that no admin has written into the member list stops counting this long after its invite expired. Until
/// then the invite must stay in `closed_invites`, once it is there.
const JOIN_AFTER_EXPIRY: u64 = 31 * DAY;
/// From the moment an invite is seen closed, it can be valid for `MAX_VALIDITY`; add the time above and a day.
pub(crate) const KEEP_CLOSED: u64 = MAX_VALIDITY + JOIN_AFTER_EXPIRY + DAY;

pub const MAX_ROOMS: usize = 64;
const MAX_LEFT: usize = 1000;
/// Open invites by one member, and by the room key or one admin.
pub const MAX_INVITES_OF_MEMBER: usize = 16;
pub const MAX_INVITES_OF_ADMIN: usize = 200;
const MAX_CLOSED_KEPT: usize = 4000;

/// All rooms of this device. Serialise it to store it; reading it back checks every signature again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rooms {
    alan: Id,
    me: Id,
    ip: Ipv4Addr,
    registry: Option<Signed<Registry>>,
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
    on: bool,
    seen: Seen,
    room: Option<Signed<RoomDoc>>,
    rules: Option<Signed<Rules>>,
    members: Option<Signed<Members>>,
    invites: BTreeMap<Id, OpenInvite>,
    /// Invites that were closed, and when this device first saw that.
    closed: BTreeMap<Id, u64>,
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
    pub warnings: Vec<Warning>,
}

/// Accepted, but somebody should look at it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
    /// The entry is ignored: the address belongs to another device, or the device has another address.
    AddressTaken { id: Id, ip: Ipv4Addr },
    /// An admin who may not invite added a device, and this one has not seen a join for it.
    AddedWithoutInvite { id: Id },
    /// Versions in between were not seen, so it is not known whether their signer kept to all rules.
    SkippedVersions { count: u64 },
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
    pub name: String,
    pub ip: Ipv4Addr,
    pub only: Option<Vec<Id>>,
    pub admin: bool,
    /// Joined by an invite, and no admin has written it into the list yet.
    pub pending: bool,
    /// Another member's name looks the same: show part of the id as well.
    pub look_alike: bool,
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
    /// `alan` is the public Alan key, `ip` this device's address.
    pub fn new(alan: Id, me: Id, ip: Ipv4Addr) -> Self {
        Rooms {
            alan,
            me,
            ip,
            registry: None,
            rooms: Vec::new(),
            left: Vec::new(),
            addresses: Addresses::new(me, ip),
        }
    }

    pub fn save(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("only keys that are strings")
    }

    /// Reads what `save` wrote. If this fails, do not start with an empty state without asking: the newest seen
    /// versions would be forgotten, and removed members could come back.
    pub fn restore(saved: &[u8], alan: Id, me: Id) -> Result<Self> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Stored {
            alan: Id,
            me: Id,
            ip: Ipv4Addr,
            registry: Option<Signed<Registry>>,
            rooms: Vec<Room>,
            left: Vec<(Id, Seen)>,
            addresses: Addresses,
        }
        let s: Stored = serde_json::from_slice(saved).map_err(|_| Refused::Damaged)?;
        let consistent = s.alan == alan
            && s.me == me
            && s.registry.as_ref().is_none_or(|r| *r.by() == alan)
            && s.rooms.iter().all(Room::is_consistent)
            && s.addresses.holds(&me, s.ip);
        if !consistent {
            return Err(Refused::Damaged);
        }
        Ok(Rooms {
            alan: s.alan,
            me: s.me,
            ip: s.ip,
            registry: s.registry,
            rooms: s.rooms,
            left: s.left,
            addresses: s.addresses,
        })
    }

    pub fn me(&self) -> Id {
        self.me
    }

    pub fn ip(&self) -> Ipv4Addr {
        self.ip
    }

    pub fn registry(&self) -> Option<&Signed<Registry>> {
        self.registry.as_ref()
    }

    pub fn is_banned(&self, id: &Id) -> bool {
        self.registry
            .as_ref()
            .is_some_and(|r| r.content().banned.contains(id))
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
    pub fn add_room(&mut self, id: Id) -> Result<()> {
        if self.room(&id).is_some() {
            return Ok(());
        }
        if self.rooms.len() >= MAX_ROOMS {
            return Err(Refused::Limit);
        }
        let left = self.left.iter().position(|(left, _)| *left == id);
        let seen = left.map(|at| self.left.remove(at).1).unwrap_or_default();
        self.rooms.push(Room {
            id,
            on: true,
            seen,
            room: None,
            rules: None,
            members: None,
            invites: BTreeMap::new(),
            closed: BTreeMap::new(),
        });
        Ok(())
    }

    /// Forgets a room, except for the newest versions seen.
    pub fn leave(&mut self, id: &Id) -> Result<()> {
        let room = self.rooms.remove(self.position(id)?);
        if self.left.len() >= MAX_LEFT {
            self.left.remove(0);
        }
        self.left.push((room.id, room.seen));
        let others = &self.rooms;
        self.addresses.leave(id, |device, ip| {
            let same = |r: &&Room| r.entries().any(|(id, other)| id == device && other == ip);
            others.iter().find(same).map(|r| r.id)
        });
        // An entry that was ignored because of the forgotten room may count now.
        for room in &self.rooms {
            for (device, ip) in room.entries() {
                self.addresses.claim(*device, ip, room.id);
            }
        }
        Ok(())
    }

    /// Stops an invite on this device only. A member who is no admin can do no more, besides asking the control
    /// service to delete it.
    pub fn forget_invite(&mut self, room: &Id, invite: &Id, now: u64) -> Result<()> {
        let at = self.position(room)?;
        let room = &mut self.rooms[at];
        room.invites.remove(invite).ok_or(Refused::MissingInvite)?;
        room.closed.entry(*invite).or_insert(now);
        Ok(())
    }

    pub fn switch(&mut self, id: &Id, on: bool) -> Result<()> {
        let at = self.position(id)?;
        self.rooms[at].on = on;
        Ok(())
    }

    /// Checks a document and applies it. On an error nothing has changed.
    pub fn accept(&mut self, envelope: &Envelope, now: u64) -> Result<Change> {
        match envelope.open()? {
            Document::Registry(doc) => self.accept_registry(doc, now),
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
            Document::Members(doc) => self.accept_members(doc, now),
            Document::Invite(doc) => self.accept_invite(doc, now),
            Document::Join(doc) => self.accept_join(doc, now),
        }
    }

    fn accept_registry(&mut self, doc: Signed<Registry>, now: u64) -> Result<Change> {
        if *doc.by() != self.alan {
            return Err(Refused::WrongSigner);
        }
        let known = self.registry.as_ref().map(|r| Mark::of(r.content().version, r));
        let changed = Mark::replaced_by(known, Mark::of(doc.content().version, &doc), now)?;
        self.registry = Some(doc);
        for at in 0..self.rooms.len() {
            self.tidy(at, now);
        }
        Ok(Change::only(changed))
    }

    fn accept_members(&mut self, doc: Signed<Members>, now: u64) -> Result<Change> {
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
        let mut warnings = Vec::new();
        if *doc.by() != room.id {
            if self.is_banned(doc.by()) {
                return Err(Refused::Banned);
            }
            room.check_admins_list(&doc, &mut warnings)?;
        }

        for m in &new.members {
            if !self.addresses.claim(m.id, m.ip, new.room) {
                warnings.push(Warning::AddressTaken { id: m.id, ip: m.ip });
            }
        }
        let room = &mut self.rooms[at];
        for invite in &new.closed_invites {
            room.closed.entry(*invite).or_insert(now);
        }
        room.seen.members = Some(mark);
        room.members = Some(doc);
        self.tidy(at, now);
        Ok(Change {
            changed: true,
            warnings,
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
        if self.is_banned(&new.id) {
            return Err(Refused::Banned);
        }
        let list = room.members.as_ref().ok_or(Refused::MissingRules)?.content();
        if list.removed.contains(&new.id) {
            return Err(Refused::Removed);
        }
        let already = room.entries().any(|(id, _)| *id == new.id);
        if !already && room.entries().count() >= MAX_MEMBERS {
            return Err(Refused::Full);
        }
        let mut change = Change::only(true);
        if !self.addresses.claim(new.id, new.ip, new.room) {
            let (id, ip) = (new.id, new.ip);
            change.warnings.push(Warning::AddressTaken { id, ip });
        }
        if let Some(open) = self.rooms[at].invites.get_mut(&new.invite) {
            open.join = Some((doc, now));
        }
        Ok(change)
    }

    /// Drops invites and joins that no longer count.
    fn tidy(&mut self, at: usize, now: u64) {
        let room = &self.rooms[at];
        let counts = |(key, open): (&Id, &OpenInvite)| {
            let list = room.members.as_ref().map(Signed::content);
            let invite = open.invite.content();
            let end = match &open.join {
                Some(_) => invite.expires + JOIN_AFTER_EXPIRY,
                None => invite.expires,
            };
            let joined = open.join.as_ref().map(|(j, _)| j.content().id);
            let gone = |id: Id| list.is_some_and(|l| l.removed.contains(&id));
            now < end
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

        room.closed
            .retain(|_, since| now < since.saturating_add(KEEP_CLOSED));
        while room.closed.len() > MAX_CLOSED_KEPT {
            let oldest = room
                .closed
                .iter()
                .min_by_key(|(_, since)| **since)
                .map(|(k, _)| *k);
            oldest.map(|k| room.closed.remove(&k));
        }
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
        enough && list.get(id).is_some() && !self.is_banned(id)
    }

    /// Everybody who belongs to a room, whether it is alive or not: listed or joined, not banned, and with an
    /// address of their own.
    pub fn members(&self, room: &Room) -> Vec<CurrentMember> {
        let listed = room.member_list().map_or(&[][..], |l| &l.members);
        let member = |id: &Id, name: &str, ip, only: Option<Vec<Id>>, pending: bool| CurrentMember {
            id: *id,
            name: name.into(),
            ip,
            only,
            admin: !pending && room.rules().is_some_and(|r| r.admins.contains(id)),
            pending,
            look_alike: false,
        };
        let listed = listed
            .iter()
            .map(|m| member(&m.id, &m.name, m.ip, m.only.clone(), false));
        let joined = room.joined().map(|j| member(&j.id, &j.name, j.ip, None, true));
        let mut all: Vec<_> = listed
            .chain(joined)
            .filter(|m| !self.is_banned(&m.id) && self.addresses.holds(&m.id, m.ip))
            .collect();

        let mut looks: BTreeMap<String, usize> = BTreeMap::new();
        for m in &all {
            *looks.entry(text::look(&m.name)).or_default() += 1;
        }
        for m in &mut all {
            m.look_alike = looks[&text::look(&m.name)] > 1;
        }
        all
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
            ip: self.ip,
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
            warnings: Vec::new(),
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

    pub fn rules(&self) -> Option<&Rules> {
        self.rules.as_ref().map(Signed::content)
    }

    pub fn member_list(&self) -> Option<&Members> {
        self.members.as_ref().map(Signed::content)
    }

    pub fn name(&self) -> Option<&str> {
        self.rules().map(|r| r.name.as_str())
    }

    pub fn names(&self) -> Option<&BTreeMap<String, NameEntry>> {
        self.member_list().map(|m| &m.names)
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

    pub(crate) fn closed_since(&self, invite: &Id) -> Option<u64> {
        self.closed.get(invite).copied()
    }

    /// The joins that count and are not written into the list, in the order in which they were seen.
    pub(crate) fn joined(&self) -> impl Iterator<Item = &Join> {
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

    fn entries(&self) -> impl Iterator<Item = (&Id, Ipv4Addr)> {
        let listed = self.member_list().map_or(&[][..], |l| &l.members);
        let listed = listed.iter().map(|m| (&m.id, m.ip));
        listed.chain(self.joined().map(|j| (&j.id, j.ip)))
    }

    /// Checks a member list that the room key did not sign. Its signature and version are checked already.
    fn check_admins_list(&self, doc: &Signed<Members>, warnings: &mut Vec<Warning>) -> Result<()> {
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
            match new.get(&before.id) {
                None if protected(&before.id) => return Err(Refused::Protected),
                // Nobody's address ever changes, and a wrong one would shut a member out.
                Some(after) if after.ip != before.ip => return Err(Refused::NotAllowed),
                _ => {}
            }
        }

        // The rest compares with the version just before. If versions were missed, somebody else may have made the
        // change, and refusing the list would keep this device on an old one, with members who were removed since.
        let skipped = new.version - old.version - 1;
        if skipped > 0 {
            warnings.push(Warning::SkippedVersions { count: skipped });
            return Ok(());
        }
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
        let mut names = old.names.clone();
        names.retain(|_, entry| new.get(&entry.id).is_some());
        if rules.names_by == Who::Owner && names != new.names {
            return Err(Refused::NotAllowed);
        }
        if rules.invite == Who::Owner {
            let known: BTreeSet<&Id> = self.entries().map(|(id, _)| id).collect();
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

/// Takes those out of `only` who are not in the list.
pub(crate) fn keep_members(member: &mut Member, list: &Members) {
    if let Some(only) = &mut member.only {
        only.retain(|id| list.get(id).is_some());
    }
}
