//! Builders for the next correct document of each kind.
//!
//! None of them changes the state: publish the envelopes and pass each to `Rooms::accept`, in the order given.
//! Each is accepted by a copy of the state first, so what a builder returns is what other members accept. `random` is
//! asked for the bytes of secrets and nonces.

use std::{collections::BTreeSet, net::Ipv4Addr};

use uuid::Uuid;

use crate::{
    Id, Random, Refused, Result, RoomSecret, Secret, Signer,
    addresses::first_free,
    code::InviteCode,
    desk::Desk,
    documents::{
        About, FORMAT, Invite, Join, MAX_CLOSED_INVITES, MAX_LABEL, MAX_RELAYS, MAX_REMOVED, MAX_SITES,
        Member, Members, More, RoomDoc, Rules, Site, Who, check_relay,
    },
    envelope::{Envelope, Payload, Signed},
    rooms::{LAST_SECRETS, MAX_VALIDITY, MAX_VALIDITY_OF_MEMBERS_INVITE, Right, Room, Rooms, keep_members},
    sealed::Kind,
    text::{check_display_name, check_name, check_visible},
};

/// How long a new member list is valid. A day less than the most that others accept, for clocks that differ.
pub const LIST_VALIDITY: u64 = 30 * 86_400;

/// So many closed invites remain in a list that would be too large.
const FEW_CLOSED: usize = 100;

/// How much goes into a member list.
#[derive(Clone, Copy)]
struct Extent {
    joins: bool,
    /// The most closed invites.
    closed: usize,
}

/// The first documents of a room, in the order in which they are accepted.
#[derive(Debug, Clone)]
pub struct NewRoom {
    pub id: Id,
    pub room: Envelope,
    pub rules: Envelope,
    pub members: Envelope,
}

/// The rules to change; `None` keeps what there is.
#[derive(Debug, Clone, Default)]
pub struct RulesChange {
    pub name: Option<String>,
    pub admins: Option<Vec<Id>>,
    pub invite: Option<Who>,
    pub remove: Option<Who>,
    pub names_by: Option<Who>,
    pub relays: Option<Vec<String>>,
}

/// The next member list while it is being made: the document, and what is sealed in it.
struct Draft {
    list: Members,
    /// `None` if they are not to be changed.
    sites: Option<Vec<Site>>,
}

impl Draft {
    fn member(&mut self, device: &Id) -> Result<&mut Member> {
        let found = self.list.members.iter_mut().find(|m| m.id == *device);
        found.ok_or(Refused::NotAMember)
    }
}

impl InviteCode {
    /// The document with which the owner of this code joins, as somebody's PC or as a machine, and the secret of the
    /// room, for `Rooms::know_secret`. `invite` comes from the front desk.
    pub fn join(
        &self,
        invite: &Envelope,
        device: &Secret,
        display_name: &str,
        machine: bool,
        random: Random,
    ) -> Result<(Envelope, RoomSecret)> {
        check_display_name(display_name)?;
        let invite = invite.open_as::<Invite>()?;
        let invite = invite.content();
        let id = self.key.id();
        if invite.room != self.room || invite.invite != id {
            return Err(Refused::MissingInvite);
        }
        let secret = self.key.unlock(&self.room, &invite.secret, &invite.lock);
        let secret = secret.ok_or(Refused::NoSecret)?;
        let name = secret.seal(Kind::JoinName, Some(&device.id()), 0, &display_name, random)?;
        let join = Join::new(self.room, id, device, name);
        Ok((sign(Join { machine, ..join }, &self.key)?, secret))
    }
}

impl Rooms {
    /// A room with this device as its only member. The room key is new and random, and must be kept.
    pub fn new_room(
        &self,
        room_key: &dyn Signer,
        desk: &Desk,
        name: &str,
        display_name: &str,
        now: u64,
        random: Random,
    ) -> Result<NewRoom> {
        check_name(name)?;
        check_display_name(display_name)?;
        let (id, me) = (room_key.id(), self.me());
        let secret = RoomSecret::random(id, random);
        let about = About {
            name: name.into(),
            ..About::default()
        };
        let member = Member {
            id: me,
            name: secret.seal(Kind::Name, Some(&me), 1, &display_name, random)?,
            ip_n: 0,
            lock: secret.lock(&me, random),
            only: None,
            machine: false,
            more: More::new(),
        };
        let room = RoomDoc {
            format: FORMAT,
            room: id,
            version: 1,
            created_by: me,
            more: More::new(),
        };
        let rules = Rules {
            format: FORMAT,
            room: id,
            version: 1,
            admins: vec![],
            invite: Who::Admins,
            remove: Who::Admins,
            names_by: Who::Admins,
            about: secret.seal(Kind::About, None, 1, &about, random)?,
            more: More::new(),
        };
        let members = Members {
            format: FORMAT,
            room: id,
            version: 1,
            rules: 1,
            expires: now + LIST_VALIDITY,
            secret: secret.id(),
            room_lock: secret.lock(&id, random),
            older: None,
            members: vec![member],
            removed: vec![],
            closed_invites: vec![],
            sites: None,
            more: More::new(),
        };
        let new = NewRoom {
            id,
            room: sign(room, room_key)?,
            rules: sign(rules, room_key)?,
            members: sign(members, room_key)?,
        };
        let mut copy = self.clone();
        copy.add_room(id, desk.clone())?;
        for envelope in [&new.room, &new.rules, &new.members] {
            copy.accept(envelope, now)?;
        }
        Ok(new)
    }

    /// Joins are written into the member list first, as a change of rules can end the invites they came with.
    pub fn change_rules(
        &self,
        room_key: &dyn Signer,
        change: RulesChange,
        now: u64,
        random: Random,
    ) -> Result<Vec<Envelope>> {
        let room = self.known(&room_key.id())?;
        let mut rules = room.rules().ok_or(Refused::MissingRules)?.clone();
        rules.version = room.seen_rules() + 1;
        rules.admins = change.admins.unwrap_or(rules.admins);
        rules.invite = change.invite.unwrap_or(rules.invite);
        rules.remove = change.remove.unwrap_or(rules.remove);
        rules.names_by = change.names_by.unwrap_or(rules.names_by);
        if change.name.is_some() || change.relays.is_some() {
            let mut about = room.about_or_default();
            about.name = change.name.unwrap_or(about.name);
            about.relays = change.relays.unwrap_or(about.relays);
            check_name(&about.name)?;
            at_most(about.relays.len(), MAX_RELAYS)?;
            about.relays.iter().try_for_each(|r| check_relay(r))?;
            let secret = room.current_secret().ok_or(Refused::NoSecret)?;
            rules.about = secret.seal(Kind::About, None, rules.version, &about, random)?;
        }
        let mut result = match self.merge_joins(&room.id(), room_key, now, random) {
            Err(Refused::Limit | Refused::TooLarge) => vec![],
            merged => Vec::from_iter(merged?),
        };
        result.push(sign(rules, room_key)?);
        self.tried(result, now)
    }

    /// For a new PC in place of the one that created the room.
    pub fn change_creator(&self, room_key: &dyn Signer, device: Id, now: u64) -> Result<Envelope> {
        let room = self.known(&room_key.id())?;
        let doc = RoomDoc {
            version: room.seen_room() + 1,
            created_by: device,
            ..room.room_doc().ok_or(Refused::MissingRules)?.clone()
        };
        self.tried_one(sign(doc, room_key)?, now)
    }

    /// Valid for as long as asked, but no longer than others accept. `invite_key` is new and random. Its only copy goes into the code.
    #[allow(clippy::too_many_arguments)]
    pub fn invite(
        &self,
        room: &Id,
        signer: &dyn Signer,
        invite_key: Secret,
        label: &str,
        valid_for: u64,
        now: u64,
        random: Random,
    ) -> Result<(Envelope, InviteCode)> {
        let known = self.known(room)?;
        let longest = match self.may(known, &signer.id(), Right::SignMembers) {
            true => MAX_VALIDITY,
            false => MAX_VALIDITY_OF_MEMBERS_INVITE,
        };
        let secret = known.current_secret().ok_or(Refused::NoSecret)?;
        let id = invite_key.id();
        let label = match label {
            "" => None,
            label => {
                check_visible(label, MAX_LABEL)?;
                Some(secret.seal(Kind::Label, Some(&id), 0, &label, random)?)
            }
        };
        let doc = Invite {
            format: FORMAT,
            room: *room,
            invite: id,
            expires: now.saturating_add(valid_for.min(longest)),
            secret: secret.id(),
            lock: secret.lock(&id, random),
            label,
            more: More::new(),
        };
        let envelope = self.tried_one(sign(doc, signer)?, now)?;
        let code = InviteCode {
            room: *room,
            key: invite_key,
            desk: known.desk().clone(),
        };
        Ok((envelope, code))
    }

    /// Whether `merge_joins` has something to do.
    pub fn has_joins(&self, room: &Id) -> bool {
        self.room(room).is_some_and(|r| r.joined().next().is_some())
    }

    /// Writes joins into the member list and closes their invites; `None` if there are none.
    pub fn merge_joins(
        &self,
        room: &Id,
        signer: &dyn Signer,
        now: u64,
        random: Random,
    ) -> Result<Option<Envelope>> {
        let known = self.known(room)?;
        if !self.has_joins(room) {
            return Ok(None);
        }
        let all = Extent {
            joins: true,
            closed: MAX_CLOSED_INVITES,
        };
        let list = self.list(known, signer, now, random, all, &|_| false, &|_| Ok(()))?;
        self.tried_one(sign(list, signer)?, now).map(Some)
    }

    /// Whether it is time to renew the member list. Only somebody with `Right::SignMembers` can.
    pub fn renewal_due(&self, room: &Id, now: u64) -> bool {
        let expires = self.room(room).and_then(Room::expires);
        expires.is_some_and(|e| e < now.saturating_add(LIST_VALIDITY / 2))
    }

    pub fn renew(&self, room: &Id, signer: &dyn Signer, now: u64, random: Random) -> Result<Envelope> {
        self.next_members(room, signer, now, random, |_| Ok(()))
    }

    /// Removes a device. The room key can also remove an admin, which takes new rules as well.
    pub fn remove(
        &self,
        room: &Id,
        signer: &dyn Signer,
        device: &Id,
        now: u64,
        random: Random,
    ) -> Result<Vec<Envelope>> {
        let known = self.known(room)?;
        self.allowed(known, signer, Right::Remove)?;
        if known.created_by() == Some(*device) {
            return Err(Refused::Protected);
        }
        let mut result = Vec::new();
        let mut new_rules = None;
        let rules = known.rules().ok_or(Refused::MissingRules)?;
        if rules.admins.contains(device) {
            if signer.id() != *room {
                return Err(Refused::Protected);
            }
            let mut rules = rules.clone();
            rules.version = known.seen_rules() + 1;
            rules.admins.retain(|a| a != device);
            new_rules = Some(rules.version);
            result.push(sign(rules, signer)?);
        }
        let joined = known.joined().any(|j| j.id == *device);
        if !joined && known.member_list().and_then(|l| l.get(device)).is_none() {
            return Err(Refused::NotAMember);
        }
        // Whoever is being removed may have invited helpers.
        let refused = |j: &Join| j.id == *device || known.invited_by(&j.id) == Some(device);
        result.push(self.build_members(known, signer, now, random, refused, |draft| {
            let list = &mut draft.list;
            list.members.retain(|m| m.id != *device);
            list.removed.retain(|id| id != device);
            list.removed.push(*device);
            list.rules = new_rules.unwrap_or(list.rules);
            Ok(())
        })?);
        self.tried(result, now)
    }

    /// Lets a removed device accept an invite again.
    pub fn readmit(
        &self,
        room: &Id,
        signer: &dyn Signer,
        device: &Id,
        now: u64,
        random: Random,
    ) -> Result<Envelope> {
        self.allowed(self.known(room)?, signer, Right::Remove)?;
        self.next_members(room, signer, now, random, |draft| {
            draft.list.removed.retain(|id| id != device);
            Ok(())
        })
    }

    /// Cancels an invite. Whoever has joined with it and is not written into the list yet is not let in either.
    pub fn close_invite(
        &self,
        room: &Id,
        signer: &dyn Signer,
        invite: &Id,
        now: u64,
        random: Random,
    ) -> Result<Envelope> {
        let refused = |j: &Join| j.invite == *invite;
        let envelope = self.build_members(self.known(room)?, signer, now, random, refused, |draft| {
            let list = &mut draft.list;
            if !list.closed_invites.contains(invite) {
                list.closed_invites.push(*invite);
            }
            Ok(())
        })?;
        self.tried_one(envelope, now)
    }

    /// Sets the only members that one talks to; `None` for all.
    pub fn set_only(
        &self,
        room: &Id,
        signer: &dyn Signer,
        device: &Id,
        only: Option<Vec<Id>>,
        now: u64,
        random: Random,
    ) -> Result<Envelope> {
        self.next_members(room, signer, now, random, |draft| {
            if only.iter().flatten().any(|id| draft.list.get(id).is_none()) {
                return Err(Refused::NotAMember);
            }
            draft.member(device)?.only.clone_from(&only);
            Ok(())
        })
    }

    /// Says whether a member is a machine or somebody's PC.
    pub fn set_machine(
        &self,
        room: &Id,
        signer: &dyn Signer,
        device: &Id,
        machine: bool,
        now: u64,
        random: Random,
    ) -> Result<Envelope> {
        self.next_members(room, signer, now, random, |draft| {
            draft.member(device)?.machine = machine;
            Ok(())
        })
    }

    /// Points a name in `.alan` to a member: a new one, or that with the same id.
    pub fn set_site(
        &self,
        room: &Id,
        signer: &dyn Signer,
        site: Site,
        now: u64,
        random: Random,
    ) -> Result<Envelope> {
        check_name(&site.name)?;
        self.change_sites(room, signer, now, random, |list, sites| {
            if list.get(&site.device).is_none() {
                return Err(Refused::NotAMember);
            }
            match sites.iter_mut().find(|s| s.id == site.id) {
                // What a later Alan has added stays.
                Some(known) => {
                    let more = std::mem::take(&mut known.more);
                    *known = Site { more, ..site.clone() };
                }
                None => sites.push(site.clone()),
            }
            at_most(sites.len(), MAX_SITES)
        })
    }

    pub fn remove_site(
        &self,
        room: &Id,
        signer: &dyn Signer,
        site: &Uuid,
        now: u64,
        random: Random,
    ) -> Result<Envelope> {
        self.change_sites(room, signer, now, random, |_, sites| {
            sites.retain(|s| s.id != *site);
            Ok(())
        })
    }

    fn change_sites(
        &self,
        room: &Id,
        signer: &dyn Signer,
        now: u64,
        random: Random,
        change: impl Fn(&Members, &mut Vec<Site>) -> Result<()>,
    ) -> Result<Envelope> {
        let known = self.known(room)?;
        self.allowed(known, signer, Right::Names)?;
        self.next_members(room, signer, now, random, |draft| {
            let mut sites = known.sites();
            change(&draft.list, &mut sites)?;
            draft.sites = Some(sites);
            Ok(())
        })
    }

    fn known(&self, room: &Id) -> Result<&Room> {
        self.room(room).ok_or(Refused::UnknownRoom)
    }

    fn allowed(&self, room: &Room, signer: &dyn Signer, right: Right) -> Result<()> {
        let allowed = self.may(room, &signer.id(), right);
        allowed.then_some(()).ok_or(Refused::NotAllowed)
    }

    fn next_members(
        &self,
        room: &Id,
        signer: &dyn Signer,
        now: u64,
        random: Random,
        change: impl Fn(&mut Draft) -> Result<()>,
    ) -> Result<Envelope> {
        let envelope = self.build_members(self.known(room)?, signer, now, random, |_| false, change)?;
        self.tried_one(envelope, now)
    }

    /// The next member list, signed. If it gets too large, joins wait for a later one, and then invites are forgotten
    /// that were closed long ago: nothing that others can fill up may prevent a change.
    fn build_members(
        &self,
        room: &Room,
        signer: &dyn Signer,
        now: u64,
        random: Random,
        refused: impl Fn(&Join) -> bool,
        change: impl Fn(&mut Draft) -> Result<()>,
    ) -> Result<Envelope> {
        self.allowed(room, signer, Right::SignMembers)?;
        let mut result = Err(Refused::Limit);
        for (joins, closed) in [
            (true, MAX_CLOSED_INVITES),
            (false, MAX_CLOSED_INVITES),
            (false, FEW_CLOSED),
        ] {
            let extent = Extent { joins, closed };
            result = self
                .list(room, signer, now, random, extent, &refused, &change)
                .and_then(|list| sign(list, signer));
            if !matches!(result, Err(Refused::Limit | Refused::TooLarge)) {
                break;
            }
        }
        result
    }

    /// The next member list, valid for the full time again, with all joins written into it that are not `refused`.
    #[allow(clippy::too_many_arguments)]
    fn list(
        &self,
        room: &Room,
        signer: &dyn Signer,
        now: u64,
        random: Random,
        extent: Extent,
        refused: &dyn Fn(&Join) -> bool,
        change: &dyn Fn(&mut Draft) -> Result<()>,
    ) -> Result<Members> {
        let old = room.member_list().ok_or(Refused::MissingRules)?;
        let mut list = old.clone();
        list.version = room.seen_members() + 1;
        list.rules = room.rules().ok_or(Refused::MissingRules)?.version;
        list.expires = now.saturating_add(LIST_VALIDITY);

        list.closed_invites
            .retain(|i| room.closed_until(i).is_some_and(|end| now < end));
        let closed_before = list.closed_invites.len();

        let mut turned_away = false;
        let mut taken: BTreeSet<Ipv4Addr> = list.members.iter().map(Member::ip).collect();
        let joined: Vec<Join> = room.joined().filter(|_| extent.joins).cloned().collect();
        for join in joined {
            let unwanted = room.unwanted.contains(&join.invite);
            // Who joins gives way to those in the list, and keeps this address from then on.
            let free = first_free(&join.id, &taken);
            let Some(ip_n) = free.filter(|_| !refused(&join) && !unwanted) else {
                list.closed_invites.push(join.invite);
                turned_away = true;
                continue;
            };
            let member = Member {
                id: join.id,
                // Both are written below, with the secret of the new list.
                name: String::new(),
                ip_n,
                lock: String::new(),
                only: None,
                machine: join.machine,
                more: More::new(),
            };
            taken.insert(member.ip());
            list.members.push(member);
        }
        // Also the invites of those who joined twice.
        for (invite, join) in room.invites() {
            let invite = invite.content().invite;
            let done = join.is_some_and(|j| list.get(&j.content().id).is_some());
            if done && !list.closed_invites.contains(&invite) {
                list.closed_invites.push(invite);
            }
        }
        let mut draft = Draft { list, sites: None };
        change(&mut draft)?;
        let Draft { mut list, mut sites } = draft;
        let present = list.clone();
        list.members.iter_mut().for_each(|m| keep_members(m, &present));
        // Those who were removed first need a new invite to come back, like anybody.
        let too_many = list.removed.len().saturating_sub(MAX_REMOVED);
        list.removed.drain(..too_many);
        let too_many = list.closed_invites.len().saturating_sub(extent.closed);
        if too_many > 0 {
            list.closed_invites[..closed_before].sort_by_key(|invite| room.closed_until(invite));
            list.closed_invites.drain(..too_many.min(closed_before));
        }

        let gone = old.members.iter().any(|m| present.get(&m.id).is_none());
        let removed = present.removed.iter().any(|id| !old.removed.contains(id));
        if gone && sites.is_none() && self.may(room, &signer.id(), Right::Names) {
            let known = room.sites();
            let left: Vec<Site> = known
                .iter()
                .filter(|s| present.get(&s.device).is_some())
                .cloned()
                .collect();
            sites = (left != known).then_some(left);
        }
        self.seal_list(room, &mut list, sites, gone || removed || turned_away, random)?;
        Ok(list)
    }

    /// Gives the list its secret: a new one if somebody may not read on, or if this device does not have the current one.
    fn seal_list(
        &self,
        room: &Room,
        list: &mut Members,
        sites: Option<Vec<Site>>,
        somebody_is_out: bool,
        random: Random,
    ) -> Result<()> {
        let current = room.current_secret().filter(|_| !somebody_is_out).cloned();
        let is_new = current.is_none();
        let secret = current.unwrap_or_else(|| RoomSecret::random(room.id(), random));
        if is_new {
            list.secret = secret.id();
            list.room_lock = secret.lock(&room.id(), random);
        }
        let version = list.version;
        for member in &mut list.members {
            if is_new || member.lock.is_empty() {
                member.lock = secret.lock(&member.id, random);
            }
            if member.name.is_empty() {
                let mut joins = room.joined();
                let name = joins.find(|j| j.id == member.id).and_then(|j| room.name_in(j));
                let name = name.unwrap_or_else(|| member.id.to_string()[..8].into());
                member.name = secret.seal(Kind::Name, Some(&member.id), version, &name, random)?;
            }
        }
        if let Some(sites) = sites {
            let sealed = || secret.seal(Kind::Sites, None, version, &sites, random);
            list.sites = (!sites.is_empty()).then(sealed).transpose()?;
        }

        let known = room.older_secrets();
        let missing = |s: &&RoomSecret| **s != secret && !known.contains(s) && room.needs(&s.id());
        if is_new || room.secrets().iter().any(|s| missing(&s)) {
            let before = room.current_secret().filter(|s| **s != secret);
            let mut older: Vec<&RoomSecret> = before.into_iter().chain(&known).collect();
            older.extend(
                room.secrets()
                    .iter()
                    .filter(missing)
                    .filter(|s| Some(*s) != before),
            );
            let mut at = 0;
            older.retain(|s| {
                at += 1;
                at <= LAST_SECRETS || room.needs(&s.id())
            });
            // As an `Id` only for its hexadecimal form.
            let older: Vec<Id> = older.iter().map(|s| Id::from_bytes(s.to_bytes())).collect();
            let sealed = || secret.seal(Kind::Older, None, version, &older, random);
            list.older = (!older.is_empty()).then(sealed).transpose()?;
        }
        Ok(())
    }

    fn tried(&self, envelopes: Vec<Envelope>, now: u64) -> Result<Vec<Envelope>> {
        let mut copy = self.clone();
        for envelope in &envelopes {
            copy.accept(envelope, now)?;
        }
        Ok(envelopes)
    }

    fn tried_one(&self, envelope: Envelope, now: u64) -> Result<Envelope> {
        self.clone().accept(&envelope, now)?;
        Ok(envelope)
    }
}

fn at_most(count: usize, limit: usize) -> Result<()> {
    (count <= limit).then_some(()).ok_or(Refused::Limit)
}

fn sign<T: Payload>(content: T, key: &dyn Signer) -> Result<Envelope> {
    Ok(Signed::new(content, key)?.into_envelope())
}
