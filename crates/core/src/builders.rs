//! Builders for the next correct document of each kind.
//!
//! None of them changes the state: publish the envelopes and pass each to `Rooms::accept`, in the order given.
//! Each is accepted by a copy of the state first, so what a builder returns is what other members accept.

use crate::{
    Id, Refused, Result, Secret, Signer,
    addresses::Address,
    code::InviteCode,
    documents::{
        Invite, Join, MAX_CLOSED_INVITES, MAX_REMOVED, Member, Members, NameEntry, RoomDoc, Rules, Who,
    },
    envelope::{Envelope, Payload, Signed},
    rooms::{MAX_VALIDITY, MAX_VALIDITY_OF_MEMBERS_INVITE, Right, Room, Rooms, keep_members},
};

/// How long a new member list is valid. A day less than the most that others accept, for clocks that differ.
pub const LIST_VALIDITY: u64 = 30 * 86_400;

/// So many closed invites remain in a list that would be too large.
const FEW_CLOSED: usize = 100;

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

impl InviteCode {
    /// The document with which the owner of this code joins, as somebody's PC or as a machine.
    pub fn join(
        &self,
        device: &Secret,
        display_name: &str,
        address: &Address,
        machine: bool,
    ) -> Result<Envelope> {
        let join = Join::new(self.room, self.key.id(), device, display_name, address);
        sign(Join { machine, ..join }, &self.key)
    }
}

impl Rooms {
    /// A room with this device as its only member. The room key is new and random, and must be kept.
    pub fn new_room(
        &self,
        room_key: &dyn Signer,
        name: &str,
        display_name: &str,
        now: u64,
    ) -> Result<NewRoom> {
        let id = room_key.id();
        let me = Member {
            id: self.me(),
            name: display_name.into(),
            ip: self.ip(),
            ip_sig: self.address().ip_sig.clone(),
            only: None,
            machine: false,
        };
        let new = NewRoom {
            id,
            room: sign(
                RoomDoc {
                    room: id,
                    version: 1,
                    created_by: self.me(),
                },
                room_key,
            )?,
            rules: sign(
                Rules {
                    room: id,
                    version: 1,
                    name: name.into(),
                    admins: vec![],
                    invite: Who::Admins,
                    remove: Who::Admins,
                    names_by: Who::Admins,
                    relays: vec![],
                },
                room_key,
            )?,
            members: sign(
                Members {
                    room: id,
                    version: 1,
                    rules: 1,
                    expires: now + LIST_VALIDITY,
                    members: vec![me],
                    removed: vec![],
                    closed_invites: vec![],
                    names: Default::default(),
                },
                room_key,
            )?,
        };
        let mut copy = self.clone();
        copy.add_room(id)?;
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
    ) -> Result<Vec<Envelope>> {
        let room = self.known(&room_key.id())?;
        let mut rules = room.rules().ok_or(Refused::MissingRules)?.clone();
        rules.version = room.seen_rules() + 1;
        rules.name = change.name.unwrap_or(rules.name);
        rules.admins = change.admins.unwrap_or(rules.admins);
        rules.invite = change.invite.unwrap_or(rules.invite);
        rules.remove = change.remove.unwrap_or(rules.remove);
        rules.names_by = change.names_by.unwrap_or(rules.names_by);
        rules.relays = change.relays.unwrap_or(rules.relays);
        let mut result = match self.merge_joins(&room.id(), room_key, now) {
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
            room: room.id(),
            version: room.seen_room() + 1,
            created_by: device,
        };
        self.tried_one(sign(doc, room_key)?, now)
    }

    /// Valid for as long as asked, but no longer than others accept. `invite_key` is new and random. Its only copy goes into the code.
    pub fn invite(
        &self,
        room: &Id,
        signer: &dyn Signer,
        invite_key: Secret,
        label: &str,
        valid_for: u64,
        now: u64,
    ) -> Result<(Envelope, InviteCode)> {
        let longest = match self.may(self.known(room)?, &signer.id(), Right::SignMembers) {
            true => MAX_VALIDITY,
            false => MAX_VALIDITY_OF_MEMBERS_INVITE,
        };
        let doc = Invite {
            room: *room,
            invite: invite_key.id(),
            expires: now.saturating_add(valid_for.min(longest)),
            label: label.into(),
        };
        let envelope = self.tried_one(sign(doc, signer)?, now)?;
        let code = InviteCode {
            room: *room,
            key: invite_key,
        };
        Ok((envelope, code))
    }

    /// Writes joins into the member list and closes their invites; `None` if there are none.
    pub fn merge_joins(&self, room: &Id, signer: &dyn Signer, now: u64) -> Result<Option<Envelope>> {
        match self.known(room)?.joined().next() {
            Some(_) => {}
            None => return Ok(None),
        }
        let room = self.known(room)?;
        let list = self
            .list(room, now, true, MAX_CLOSED_INVITES, &|_| false, &|_| Ok(()))
            .and_then(|list| sign(list, signer))?;
        self.tried_one(list, now).map(Some)
    }

    /// Whether it is time to renew the member list. Only somebody with `Right::SignMembers` can.
    pub fn renewal_due(&self, room: &Id, now: u64) -> bool {
        let expires = self.room(room).and_then(Room::expires);
        expires.is_some_and(|e| e < now.saturating_add(LIST_VALIDITY / 2))
    }

    pub fn renew(&self, room: &Id, signer: &dyn Signer, now: u64) -> Result<Envelope> {
        self.next_members(room, signer, now, |_| Ok(()))
    }

    /// Removes a device. The room key can also remove an admin, which takes new rules as well.
    pub fn remove(&self, room: &Id, signer: &dyn Signer, device: &Id, now: u64) -> Result<Vec<Envelope>> {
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
        result.push(self.build_members(known, signer, now, refused, |list| {
            list.members.retain(|m| m.id != *device);
            list.removed.retain(|id| id != device);
            list.removed.push(*device);
            list.rules = new_rules.unwrap_or(list.rules);
            Ok(())
        })?);
        self.tried(result, now)
    }

    /// Lets a removed device accept an invite again.
    pub fn readmit(&self, room: &Id, signer: &dyn Signer, device: &Id, now: u64) -> Result<Envelope> {
        self.allowed(self.known(room)?, signer, Right::Remove)?;
        self.next_members(room, signer, now, |list| {
            list.removed.retain(|id| id != device);
            Ok(())
        })
    }

    /// Cancels an invite. Whoever has joined with it and is not written into the list yet is not let in either.
    pub fn close_invite(&self, room: &Id, signer: &dyn Signer, invite: &Id, now: u64) -> Result<Envelope> {
        let refused = |j: &Join| j.invite == *invite;
        let envelope = self.build_members(self.known(room)?, signer, now, refused, |list| {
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
    ) -> Result<Envelope> {
        self.next_members(room, signer, now, |list| {
            if only.iter().flatten().any(|id| list.get(id).is_none()) {
                return Err(Refused::NotAMember);
            }
            let member = list.members.iter_mut().find(|m| m.id == *device);
            member.ok_or(Refused::NotAMember)?.only = only.clone();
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
    ) -> Result<Envelope> {
        self.next_members(room, signer, now, |list| {
            let member = list.members.iter_mut().find(|m| m.id == *device);
            member.ok_or(Refused::NotAMember)?.machine = machine;
            Ok(())
        })
    }

    /// Points `<name>.<room>.alan` to a member, or removes the name.
    pub fn set_name_entry(
        &self,
        room: &Id,
        signer: &dyn Signer,
        name: &str,
        device: Option<Id>,
        now: u64,
    ) -> Result<Envelope> {
        self.allowed(self.known(room)?, signer, Right::Names)?;
        self.next_members(room, signer, now, |list| {
            if device.is_some_and(|id| list.get(&id).is_none()) {
                return Err(Refused::NotAMember);
            }
            match device {
                Some(id) => list.names.insert(name.into(), NameEntry { id }),
                None => list.names.remove(name),
            };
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
        change: impl Fn(&mut Members) -> Result<()>,
    ) -> Result<Envelope> {
        let envelope = self.build_members(self.known(room)?, signer, now, |_| false, change)?;
        self.tried_one(envelope, now)
    }

    /// The next member list, signed. If it gets too large, joins wait for a later one, and then invites are forgotten
    /// that were closed long ago: nothing that others can fill up may prevent a change.
    fn build_members(
        &self,
        room: &Room,
        signer: &dyn Signer,
        now: u64,
        refused: impl Fn(&Join) -> bool,
        change: impl Fn(&mut Members) -> Result<()>,
    ) -> Result<Envelope> {
        self.allowed(room, signer, Right::SignMembers)?;
        let mut result = Err(Refused::Limit);
        for (joins, closed) in [
            (true, MAX_CLOSED_INVITES),
            (false, MAX_CLOSED_INVITES),
            (false, FEW_CLOSED),
        ] {
            result = self
                .list(room, now, joins, closed, &refused, &change)
                .and_then(|list| sign(list, signer));
            if !matches!(result, Err(Refused::Limit | Refused::TooLarge)) {
                break;
            }
        }
        result
    }

    /// The next member list, valid for the full time again, with all joins written into it that are not `refused`.
    fn list(
        &self,
        room: &Room,
        now: u64,
        joins: bool,
        most_closed: usize,
        refused: &dyn Fn(&Join) -> bool,
        change: &dyn Fn(&mut Members) -> Result<()>,
    ) -> Result<Members> {
        let mut list = room.member_list().ok_or(Refused::MissingRules)?.clone();
        list.version = room.seen_members() + 1;
        list.rules = room.rules().ok_or(Refused::MissingRules)?.version;
        list.expires = now.saturating_add(LIST_VALIDITY);

        list.closed_invites
            .retain(|i| room.closed_until(i).is_some_and(|end| now < end));
        let closed_before = list.closed_invites.len();

        let current = self.members(room);
        let joined: Vec<Join> = room.joined().filter(|_| joins).cloned().collect();
        for join in joined {
            // Somebody banned or with an address of another device is not a current member.
            let counts = current.iter().any(|m| m.id == join.id);
            let unwanted = room.unwanted.contains(&join.invite);
            if refused(&join) || unwanted || !counts || list.members.iter().any(|m| m.ip == join.ip) {
                list.closed_invites.push(join.invite);
                continue;
            }
            list.members.push(Member {
                id: join.id,
                name: join.name,
                ip: join.ip,
                ip_sig: join.ip_sig,
                only: None,
                machine: join.machine,
            });
        }
        // Also the invites of those who joined twice.
        for (invite, join) in room.invites() {
            let invite = invite.content().invite;
            let done = join.is_some_and(|j| list.get(&j.content().id).is_some());
            if done && !list.closed_invites.contains(&invite) {
                list.closed_invites.push(invite);
            }
        }
        change(&mut list)?;
        let present = list.clone();
        list.members.iter_mut().for_each(|m| keep_members(m, &present));
        list.names.retain(|_, entry| present.get(&entry.id).is_some());
        // Those who were removed first need a new invite to come back, like anybody.
        let too_many = list.removed.len().saturating_sub(MAX_REMOVED);
        list.removed.drain(..too_many);
        let too_many = list.closed_invites.len().saturating_sub(most_closed);
        if too_many > 0 {
            list.closed_invites[..closed_before].sort_by_key(|invite| room.closed_until(invite));
            list.closed_invites.drain(..too_many.min(closed_before));
        }
        Ok(list)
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

fn sign<T: Payload>(content: T, key: &dyn Signer) -> Result<Envelope> {
    Ok(Signed::new(content, key)?.into_envelope())
}
