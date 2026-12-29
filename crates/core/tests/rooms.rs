//! Who may do what in a room. `tests/vectors.rs` holds further cases, one document each.

mod common;

use std::net::Ipv4Addr;

use alan_core::{
    Id, Refused, RootKeys, RulesChange, Secret,
    addresses::Address,
    documents::{Invite, Join, MAX_CLOSED_INVITES, MAX_REMOVED, Members, NameEntry, Registry, Who},
    envelope::{Envelope, Signed, seal},
    rooms::{Change, LanRoom, MAX_INVITES_OF_MEMBER, MAX_ROOMS, MAX_VALIDITY, Right, Rooms, Warning},
};
use common::*;

const OTHER: u8 = 0x11;

fn accept_all(rooms: &mut Rooms, docs: &[Envelope], now: u64) {
    for doc in docs {
        rooms.accept(doc, now).unwrap();
    }
}

fn peers(rooms: &Rooms, now: u64) -> Vec<u8> {
    let access = rooms.access(now);
    (1..=60).filter(|n| access.permits(&id(*n))).collect()
}

fn other_room(rooms: &mut Rooms, mut list: Members) -> Change {
    list.room = id(OTHER);
    let (mut room, mut rules) = (room_doc(1), rules(1));
    (room.room, rules.room) = (id(OTHER), id(OTHER));
    rules.name = "other".into();
    rooms.add_room(id(OTHER)).unwrap();
    rooms.accept(&sign(room, OTHER), NOW).unwrap();
    rooms.accept(&sign(rules, OTHER), NOW).unwrap();
    rooms.accept(&sign(list, OTHER), NOW).unwrap()
}

#[test]
fn every_altered_byte_is_refused() {
    let json = sign(members(1, &[1, 2]), ROOM).to_json().into_bytes();
    for at in 0..json.len() {
        let mut altered = json.clone();
        altered[at] ^= 1;
        assert!(
            Envelope::parse(&altered).and_then(|e| e.open()).is_err(),
            "byte {at}"
        );
    }
    let huge = seal("room", &vec![b' '; 200 * 1024], &key(ROOM));
    assert_eq!(huge.open().err(), Some(Refused::TooLarge));
    assert_eq!(Envelope::parse(huge.to_json().as_bytes()), Err(Refused::TooLarge));
}

#[test]
fn a_room_from_the_first_day_with_the_owner_away() {
    let mut owner = Rooms::new(keys(), id(1), address(1)).unwrap();
    let new = owner.new_room(&key(ROOM), "treehouse", "Vlad", NOW).unwrap();
    owner.add_room(new.id).unwrap();
    accept_all(&mut owner, &[new.room, new.rules, new.members], NOW);
    let invite_ = |rooms: &Rooms, by: u8, n: u8| {
        rooms
            .invite(&id(ROOM), &key(by), key(n), "", DAY, NOW)
            .map(|(doc, code)| (doc, code.encode()))
    };
    let (doc, code) = invite_(&owner, ROOM, INVITE).unwrap();
    owner.accept(&doc, NOW).unwrap();

    // The friend knows the code and what the service or a member passes on.
    let code = alan_core::code::InviteCode::parse(&code).unwrap();
    let mut friend = Rooms::new(keys(), id(2), address(2)).unwrap();
    friend.add_room(code.room).unwrap();
    accept_all(&mut friend, &owner.room(&id(ROOM)).unwrap().documents(), NOW);
    assert_eq!(peers(&friend, NOW), [0u8; 0]);
    let join = code.join(&key(2), "Ana", &address(2), false).unwrap();
    assert!(friend.accept(&join, NOW).unwrap().changed);
    assert!(!friend.accept(&join, NOW).unwrap().changed);
    assert_eq!(peers(&friend, NOW), [1]);
    assert_eq!(peers(&owner, NOW), [0u8; 0]);
    owner.accept(&join, NOW).unwrap();
    assert_eq!(peers(&owner, NOW), [2]);

    // A plain member may neither invite nor merge.
    assert_eq!(invite_(&friend, 2, 0x22).err(), Some(Refused::NotAllowed));
    assert_eq!(
        friend.merge_joins(&id(ROOM), &key(2), NOW),
        Err(Refused::NotAllowed)
    );

    // Making the friend an admin writes the join into the list as well.
    let change = RulesChange {
        admins: Some(vec![id(2)]),
        ..Default::default()
    };
    let docs = owner.change_rules(&key(ROOM), change, NOW).unwrap();
    assert_eq!(docs.len(), 2);
    for rooms in [&mut owner, &mut friend] {
        accept_all(rooms, &docs, NOW);
        let room = rooms.room(&id(ROOM)).unwrap();
        assert_eq!(room.member_list().unwrap().closed_invites, [id(INVITE)]);
        assert_eq!(room.invites().count(), 0);
        assert!(rooms.members(room).iter().all(|m| !m.pending));
        assert_eq!(rooms.accept(&join, NOW), Err(Refused::Closed));
    }

    // The admin invites and merges without the owner.
    let (doc, code) = invite_(&friend, 2, 0x23).unwrap();
    friend.accept(&doc, NOW).unwrap();
    let code = alan_core::code::InviteCode::parse(&code).unwrap();
    friend
        .accept(&code.join(&key(3), "Dan", &address(3), true).unwrap(), NOW)
        .unwrap();
    let list = friend.merge_joins(&id(ROOM), &key(2), NOW).unwrap().unwrap();
    // The owner, who was away, has not seen the invite and gets only the list.
    owner.accept(&list, NOW).unwrap();
    friend.accept(&list, NOW).unwrap();
    assert_eq!(peers(&owner, NOW), [2, 3]);
    assert_eq!(friend.merge_joins(&id(ROOM), &key(2), NOW), Ok(None));
}

#[test]
fn removing() {
    let mut r = rooms(1, members(1, &[1, 2, 3, 4]));
    let room = id(ROOM);
    let mut only = members(2, &[1, 2, 3, 4]);
    only.members[3].only = Some(vec![id(1), id(3)]);
    only.names = [("game".to_string(), NameEntry { id: id(3) })].into();
    r.accept(&sign(only, ROOM), NOW).unwrap();

    assert_eq!(
        r.remove(&room, &key(3), &id(4), NOW).err(),
        Some(Refused::NotAllowed)
    );
    assert_eq!(
        r.remove(&room, &key(2), &id(1), NOW).err(),
        Some(Refused::Protected)
    );
    assert_eq!(
        r.remove(&room, &key(2), &id(2), NOW).err(),
        Some(Refused::Protected)
    );
    assert_eq!(
        r.remove(&room, &key(2), &id(7), NOW).err(),
        Some(Refused::NotAMember)
    );

    let docs = r.remove(&room, &key(2), &id(3), NOW).unwrap();
    accept_all(&mut r, &docs, NOW);
    assert_eq!(peers(&r, NOW), [2, 4]);
    let list = r.room(&room).unwrap().member_list().unwrap();
    assert!(list.names.is_empty());
    assert_eq!(list.members.last().unwrap().only, Some(vec![id(1)]));

    // Back only after an admin allows it, and with a new invite.
    r.accept(&sign(invite(INVITE), 2), NOW).unwrap();
    let back = sign(join(INVITE, 3), INVITE);
    assert_eq!(r.accept(&back, NOW), Err(Refused::Removed));
    let list = r.readmit(&room, &key(2), &id(3), NOW).unwrap();
    r.accept(&list, NOW).unwrap();
    assert_eq!(peers(&r, NOW), [2, 4]);
    r.accept(&back, NOW).unwrap();
    assert_eq!(peers(&r, NOW), [2, 3, 4]);

    // The room key removes an admin, who loses that role with it.
    let docs = r.remove(&room, &key(ROOM), &id(2), NOW).unwrap();
    assert_eq!(docs.len(), 2);
    accept_all(&mut r, &docs, NOW);
    let known = r.room(&room).unwrap();
    assert!(!r.may(known, &id(2), Right::SignMembers));
    assert!(known.rules().unwrap().admins.is_empty());

    // The creator's place goes to another device first.
    assert_eq!(
        r.remove(&room, &key(ROOM), &id(1), NOW).err(),
        Some(Refused::Protected)
    );
    let doc = r.change_creator(&key(ROOM), id(4), NOW).unwrap();
    r.accept(&doc, NOW).unwrap();
    let docs = r.remove(&room, &key(ROOM), &id(1), NOW).unwrap();
    accept_all(&mut r, &docs, NOW);
    assert_eq!(peers(&r, NOW), [0u8; 0]);
}

#[test]
fn a_member_who_invited_helpers_takes_them_along() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    let change = RulesChange {
        invite: Some(Who::Members),
        ..Default::default()
    };
    let docs = r.change_rules(&key(ROOM), change, NOW).unwrap();
    accept_all(&mut r, &docs, NOW);
    for n in 0..MAX_INVITES_OF_MEMBER as u8 {
        r.accept(&sign(invite(0x40 + n), 3), NOW).unwrap();
    }
    // A flood by one member leaves room for others.
    assert_eq!(r.accept(&sign(invite(0x60), 3), NOW), Err(Refused::Limit));
    r.accept(&sign(invite(0x61), 2), NOW).unwrap();

    r.accept(&sign(join(0x40, 5), 0x40), NOW).unwrap();
    r.accept(&sign(join(0x61, 6), 0x61), NOW).unwrap();
    assert_eq!(peers(&r, NOW), [2, 3, 5, 6]);
    // Who only joined, and is in no list yet, cannot invite.
    assert_eq!(r.accept(&sign(invite(0x62), 5), NOW), Err(Refused::NotAllowed));

    let docs = r.remove(&id(ROOM), &key(2), &id(3), NOW).unwrap();
    accept_all(&mut r, &docs, NOW);
    assert_eq!(peers(&r, NOW), [2, 6]);
    assert_eq!(
        r.accept(&sign(join(0x41, 7), 0x41), NOW),
        Err(Refused::MissingInvite)
    );
}

#[test]
fn a_cancelled_invite_lets_nobody_in() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    for (n, device) in [(0x40, 4), (0x41, 5)] {
        r.accept(&sign(invite(n), 2), NOW).unwrap();
        r.accept(&sign(join(n, device), n), NOW).unwrap();
    }
    assert_eq!(peers(&r, NOW), [2, 3, 4, 5]);
    assert_eq!(
        r.close_invite(&id(ROOM), &key(3), &id(0x40), NOW).err(),
        Some(Refused::NotAllowed)
    );
    let doc = r.close_invite(&id(ROOM), &key(2), &id(0x40), NOW).unwrap();
    r.accept(&doc, NOW).unwrap();
    assert_eq!(peers(&r, NOW), [2, 3, 5]);
    // Not even if the service or a member passes the invite on again.
    assert_eq!(r.accept(&sign(invite(0x40), 2), NOW), Err(Refused::Closed));
    assert_eq!(r.accept(&sign(join(0x40, 4), 0x40), NOW), Err(Refused::Closed));
}

#[test]
fn a_forgotten_invite_lets_nobody_in_here() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    r.accept(&sign(invite(INVITE), 2), NOW).unwrap();
    r.accept(&sign(join(INVITE, 4), INVITE), NOW).unwrap();
    assert_eq!(peers(&r, NOW), [2, 3, 4]);
    r.forget_invite(&id(ROOM), &id(INVITE), NOW).unwrap();
    assert_eq!(peers(&r, NOW), [2, 3]);
    assert_eq!(r.accept(&sign(invite(INVITE), 2), NOW), Err(Refused::Closed));
    assert_eq!(
        r.forget_invite(&id(ROOM), &id(INVITE), NOW),
        Err(Refused::MissingInvite)
    );
}

#[test]
fn invites_of_somebody_who_lost_the_right_end() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    r.accept(&sign(invite(INVITE), 2), NOW).unwrap();
    r.accept(&sign(join(INVITE, 4), INVITE), NOW).unwrap();
    assert_eq!(peers(&r, NOW), [2, 3, 4]);
    let mut new = rules(2);
    new.admins = vec![];
    r.accept(&sign(new, ROOM), NOW).unwrap();
    assert_eq!(peers(&r, NOW), [2, 3]);
    // What the former admin signed as a list earlier still holds until it is replaced.
}

#[test]
fn a_list_signed_before_the_demotion_stays_valid() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    r.accept(&sign(members(2, &[1, 2, 3, 4]), 2), NOW).unwrap();
    let mut new = rules(2);
    new.admins = vec![];
    r.accept(&sign(new, ROOM), NOW).unwrap();
    assert_eq!(peers(&r, NOW), [2, 3, 4]);
    let restored = Rooms::restore(&r.save(), keys(), id(1)).unwrap();
    assert_eq!(peers(&restored, NOW), [2, 3, 4]);
}

#[test]
fn an_unmerged_join_ends_and_a_closed_invite_is_forgotten_later() {
    let mut r = rooms(1, members(1, &[1, 2]));
    r.accept(&sign(invite(INVITE), 2), NOW).unwrap();
    let joined = sign(join(INVITE, 4), INVITE);
    assert_eq!(r.accept(&joined, NOW + DAY), Err(Refused::Expired));
    r.accept(&joined, NOW + DAY - 1).unwrap();
    let list = |version, now| {
        let mut m = members(version, &[1, 2]);
        m.expires = now + 30 * DAY;
        sign(m, ROOM)
    };
    // The invite has expired since, but the join was in time.
    r.accept(&list(2, NOW + 20 * DAY), NOW + 20 * DAY).unwrap();
    assert_eq!(peers(&r, NOW + 21 * DAY), [2, 4]);
    let late = NOW + 33 * DAY;
    r.accept(&list(3, late), late).unwrap();
    assert_eq!(peers(&r, late), [2]);

    let closed = |r: &Rooms| {
        let list = r.room(&id(ROOM)).unwrap().member_list().unwrap();
        list.closed_invites.clone()
    };
    let start = late;
    // One day valid and unused; the same with a join that others may still hold; and one that only its admin knew.
    for n in [0x41, 0x42] {
        let mut open = invite(n);
        open.expires = start + DAY;
        r.accept(&sign(open, 2), start).unwrap();
    }
    r.accept(&sign(join(0x42, 5), 0x42), start).unwrap();
    for n in [0x42, 0x41, 0x43] {
        let doc = r.close_invite(&id(ROOM), &key(2), &id(n), start).unwrap();
        r.accept(&doc, start).unwrap();
    }
    let expected: [(u64, &[u8]); 4] = [
        (0, &[0x42, 0x41, 0x43]),
        (1, &[0x42, 0x43]),
        (31, &[0x42, 0x43]),
        (32, &[]),
    ];
    for (days, expected) in expected {
        let now = start + days * DAY;
        let doc = r.renew(&id(ROOM), &key(2), now).unwrap();
        r.accept(&doc, now).unwrap();
        let expected: Vec<_> = expected.iter().map(|n| id(*n)).collect();
        assert_eq!(closed(&r), expected, "after {days} days");
    }
}

#[test]
fn a_dead_room_allows_nobody_until_it_is_renewed() {
    let mut r = rooms(1, members(1, &[1, 2]));
    let end = NOW + 30 * DAY;
    assert!(!r.renewal_due(&id(ROOM), NOW + 14 * DAY));
    assert!(r.renewal_due(&id(ROOM), NOW + 16 * DAY));
    assert_eq!(peers(&r, end - 1), [2]);
    assert_eq!(peers(&r, end), [0u8; 0]);
    let doc = r.renew(&id(ROOM), &key(2), end).unwrap();
    r.accept(&doc, end).unwrap();
    assert_eq!(peers(&r, end), [2]);

    // The newest list counts even if an older one is valid for longer.
    let mut short = members(3, &[1, 2]);
    short.expires = NOW;
    r.accept(&sign(short, ROOM), end).unwrap();
    assert_eq!(peers(&r, end), [0u8; 0]);
}

fn version(rooms: &Rooms) -> u64 {
    rooms.room(&id(ROOM)).unwrap().member_list().unwrap().version
}

/// What an admin may do only in a list that skips versions, because nobody can compare it.
fn forbidden(version: u64) -> Members {
    let mut m = members(version, &[1, 2]);
    m.rules = 2;
    m.removed = vec![id(3)];
    m.members[0].only = Some(vec![]);
    m.names.insert("bank".into(), NameEntry { id: id(2) });
    m
}

fn strict_rooms() -> Rooms {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    let mut strict = rules(2);
    (strict.remove, strict.names_by, strict.invite) = (Who::Owner, Who::Owner, Who::Owner);
    r.accept(&sign(strict, ROOM), NOW).unwrap();
    r
}

#[test]
fn an_admins_list_that_skips_versions_is_held() {
    let mut r = strict_rooms();
    assert_eq!(r.accept(&sign(forbidden(2), 2), NOW), Err(Refused::NotAllowed));
    for skipping in [3, NOW] {
        let change = r.accept(&sign(forbidden(skipping), 2), NOW).unwrap();
        assert!(change.held && !change.changed);
        assert_eq!((version(&r), peers(&r, NOW)), (1, vec![2, 3]));
    }
    // It does not use up the versions either, and falls when the one before it arrives and shows what it did.
    let mut honest = members(2, &[1, 2, 3]);
    honest.rules = 2;
    assert!(r.accept(&sign(honest, 2), NOW).unwrap().changed);
    assert_eq!((version(&r), peers(&r, NOW)), (2, vec![2, 3]));
    // What is refused in any case is not held.
    let mut without_creator = forbidden(5);
    without_creator.members.remove(0);
    assert_eq!(r.accept(&sign(without_creator, 2), NOW), Err(Refused::Protected));
    let mut by_member = members(9, &[1, 2, 3]);
    by_member.rules = 2;
    assert_eq!(r.accept(&sign(by_member, 3), NOW), Err(Refused::NotAllowed));
}

#[test]
fn a_held_list_counts_after_those_before_it_or_the_service() {
    let list = |version, who: &[u8]| sign(members(version, who), 2);
    let fresh = || rooms(1, members(1, &[1, 2, 3]));

    let mut r = fresh();
    assert!(r.accept(&list(3, &[1, 2, 3, 4, 5]), NOW).unwrap().held);
    assert!(r.accept(&list(2, &[1, 2, 3, 4]), NOW).unwrap().changed);
    assert_eq!((version(&r), peers(&r, NOW)), (3, vec![2, 3, 4, 5]));

    // The service has compared each version with the one before.
    let mut r = fresh();
    assert!(r.accept_confirmed(&list(7, &[1, 2]), NOW).unwrap().changed);
    assert_eq!((version(&r), peers(&r, NOW)), (7, vec![2]));
    // It is not trusted with anything else.
    assert_eq!(
        r.accept_confirmed(&list(9, &[2, 3]), NOW),
        Err(Refused::Protected)
    );
    let by_member = sign(members(9, &[1, 2, 3]), 3);
    assert_eq!(r.accept_confirmed(&by_member, NOW), Err(Refused::NotAllowed));

    // The first list that a device sees has none before it.
    let mut r = Rooms::new(keys(), id(3), address(3)).unwrap();
    r.add_room(id(ROOM)).unwrap();
    accept_all(&mut r, &[sign(room_doc(1), ROOM), sign(rules(1), ROOM)], NOW);
    assert!(r.accept(&list(NOW, &[1, 2, 3]), NOW).unwrap().held);
    assert!(r.accept_confirmed(&list(4, &[1, 2, 3]), NOW).unwrap().changed);

    // The room key may skip, and whatever it signs is newer than what an admin made up.
    let mut r = fresh();
    r.accept(&list(NOW, &[1, 2, 3]), NOW).unwrap();
    let docs = r.remove(&id(ROOM), &key(ROOM), &id(2), NOW).unwrap();
    accept_all(&mut r, &docs, NOW);
    r.accept(&sign(members(9, &[1, 3]), ROOM), NOW).unwrap_err(); // older rules
    assert_eq!(peers(&r, NOW), [3]);
}

#[test]
fn a_list_names_the_rules_it_was_made_under() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    let list = |version, rules, by| {
        let mut m = members(version, &[1, 2, 3]);
        m.rules = rules;
        sign(m, by)
    };
    assert_eq!(r.accept(&list(2, 2, ROOM), NOW), Err(Refused::WaitsForRules));
    r.accept(&sign(rules(2), ROOM), NOW).unwrap();
    r.accept(&list(2, 2, ROOM), NOW).unwrap();
    // Neither an admin nor the room key goes back to older rules.
    assert_eq!(r.accept(&list(3, 1, 2), NOW), Err(Refused::OlderRules));
    assert_eq!(r.accept(&list(3, 1, ROOM), NOW), Err(Refused::OlderRules));
    r.accept(&sign(rules(3), ROOM), NOW).unwrap();
    r.accept(&list(3, 2, 2), NOW).unwrap();
    // A builder uses the rules it knows, or those it makes.
    let docs = r.remove(&id(ROOM), &key(ROOM), &id(2), NOW).unwrap();
    accept_all(&mut r, &docs, NOW);
    assert_eq!(r.room(&id(ROOM)).unwrap().member_list().unwrap().rules, 4);
}

#[test]
fn an_invite_by_a_plain_member_is_short() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    let mut open = rules(2);
    open.invite = Who::Members;
    r.accept(&sign(open, ROOM), NOW).unwrap();
    let mut long = invite(INVITE);
    long.expires = NOW + 3 * DAY + 1;
    assert_eq!(r.accept(&sign(long.clone(), 3), NOW), Err(Refused::TooFarAhead));
    r.accept(&sign(long, 2), NOW).unwrap();
    let (doc, _) = r
        .invite(&id(ROOM), &key(3), key(0x41), "", 30 * DAY, NOW)
        .unwrap();
    r.accept(&doc, NOW).unwrap();
}

#[test]
fn an_admin_who_adds_without_the_right_is_reported() {
    let mut r = rooms(1, members(1, &[1, 2]));
    let mut new = rules(2);
    new.invite = Who::Owner;
    r.accept(&sign(new, ROOM), NOW).unwrap();
    let change = r.accept(&sign(members(2, &[1, 2, 5]), 2), NOW).unwrap();
    assert_eq!(change.warnings, [Warning::AddedWithoutInvite { id: id(5) }]);
}

#[test]
fn only_is_enforced_by_both_sides() {
    let mut list = members(1, &[1, 2, 3]);
    list.members[2].only = Some(vec![id(1)]);
    assert_eq!(peers(&rooms(1, list.clone()), NOW), [2, 3]);
    assert_eq!(peers(&rooms(2, list.clone()), NOW), [1]);
    assert_eq!(peers(&rooms(3, list), NOW), [1]);

    let r = rooms(1, members(1, &[1, 2, 3]));
    let set = |by, who, only| r.set_only(&id(ROOM), &key(by), &id(who), only, NOW);
    assert!(set(2, 3, Some(vec![id(1)])).is_ok());
    assert!(set(2, 2, Some(vec![])).is_ok());
    assert_eq!(set(2, 1, Some(vec![])).err(), Some(Refused::NotAllowed));
    assert!(set(ROOM, 1, Some(vec![])).is_ok());
    assert_eq!(set(3, 3, None).err(), Some(Refused::NotAllowed));
    assert_eq!(set(2, 3, Some(vec![id(7)])).err(), Some(Refused::NotAMember));
}

#[test]
fn a_machine_is_marked_when_it_joins_or_later() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    let machine = |r: &Rooms, n| {
        let all = r.members(r.room(&id(ROOM)).unwrap());
        all.iter().find(|m| m.id == id(n)).unwrap().machine
    };
    r.accept(&sign(invite(INVITE), 2), NOW).unwrap();
    let joins = Join {
        machine: true,
        ..join(INVITE, 5)
    };
    r.accept(&sign(joins, INVITE), NOW).unwrap();
    assert!(machine(&r, 5) && !machine(&r, 3));

    // The next list takes it over.
    let set = |r: &Rooms, by, who, is| r.set_machine(&id(ROOM), &key(by), &id(who), is, NOW);
    let list = set(&r, 2, 3, true).unwrap();
    r.accept(&list, NOW).unwrap();
    assert!(machine(&r, 5) && machine(&r, 3) && !machine(&r, 2));
    let list = set(&r, 2, 3, false).unwrap();
    r.accept(&list, NOW).unwrap();
    assert!(!machine(&r, 3));
    assert_eq!(set(&r, 3, 3, true).err(), Some(Refused::NotAllowed));
    assert_eq!(set(&r, 2, 7, true).err(), Some(Refused::NotAMember));
}

#[test]
fn an_address_needs_its_proof() {
    let of = |device: u8, at: u8| address_at(device, ip(at));
    let forged = Address {
        ip: ip(9).into(),
        ..address(5)
    };
    assert_eq!(
        Rooms::new(keys(), id(5), forged.clone()).err(),
        Some(Refused::AddressNotProven)
    );
    let outside = address_at(5, [192, 168, 1, 1]);
    assert_eq!(
        Rooms::new(keys(), id(5), outside).err(),
        Some(Refused::BadAddress)
    );

    // Device 5 wants the address of a gateway in another room, with an invite that it has.
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    r.accept(&sign(invite(INVITE), 2), NOW).unwrap();
    let thief = |address: &Address| {
        let join = Join::new(id(ROOM), id(INVITE), &key(5), "m5", address);
        sign(join, INVITE)
    };
    assert_eq!(r.accept(&thief(&forged), NOW), Err(Refused::AddressNotProven));
    // An admin lists the gateway with another address, to shut it out.
    let mut list = members(2, &[1, 2, 3, 9]);
    list.members[3].ip = [10, 213, 200, 200].into();
    assert_eq!(r.accept(&sign(list, 2), NOW), Err(Refused::AddressNotProven));
    let change = other_room(&mut r, members(1, &[1, 9]));
    assert!(change.warnings.is_empty());
    assert_eq!(r.access(NOW).peers[&id(9)].ip, Ipv4Addr::from(ip(9)));
    // The invite is still good for an honest address.
    r.accept(&thief(&of(5, 5)), NOW).unwrap();
    assert_eq!(peers(&r, NOW), [2, 3, 5, 9]);
}

/// The control service gives an address to somebody else at some time, so there can be two proofs for one.
#[test]
fn an_address_belongs_to_the_first_device_until_it_has_left() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    let mut list = members(1, &[1, 5, 6]);
    let taken = address_at(5, ip(3));
    (list.members[1].ip, list.members[1].ip_sig) = (taken.ip, taken.ip_sig);
    let change = other_room(&mut r, list);
    let expected = Warning::AddressTaken {
        id: id(5),
        ip: ip(3).into(),
    };
    assert_eq!(change.warnings, [expected]);
    assert_eq!(peers(&r, NOW), [2, 3, 6]);

    let docs = r.remove(&id(ROOM), &key(2), &id(3), NOW).unwrap();
    accept_all(&mut r, &docs, NOW);
    assert_eq!(peers(&r, NOW), [2, 5, 6]);
    assert_eq!(r.access(NOW).peers[&id(5)].ip, Ipv4Addr::from(ip(3)));

    // The same for a device that only had joined.
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    r.accept(&sign(invite(INVITE), 2), NOW).unwrap();
    r.accept(&sign(join(INVITE, 5), INVITE), NOW).unwrap();
    let mut list = members(1, &[1, 9]);
    let same = address_at(9, ip(5));
    (list.members[1].ip, list.members[1].ip_sig) = (same.ip, same.ip_sig);
    other_room(&mut r, list);
    assert_eq!(peers(&r, NOW), [2, 3, 5]);
    let doc = r.close_invite(&id(ROOM), &key(2), &id(INVITE), NOW).unwrap();
    r.accept(&doc, NOW).unwrap();
    assert_eq!(peers(&r, NOW), [2, 3, 9]);
}

fn numbered(n: u32) -> Secret {
    let mut bytes = [7u8; 32];
    bytes[..4].copy_from_slice(&n.to_be_bytes());
    Secret::from_bytes(&bytes)
}

fn invite_by(by: &Secret, invite: &Secret, expires: u64) -> Envelope {
    let doc = Invite {
        room: id(ROOM),
        invite: invite.id(),
        expires,
        label: "".into(),
    };
    Signed::new(doc, by).unwrap().into_envelope()
}

#[test]
fn a_member_does_not_use_up_the_invites() {
    let mut r = rooms(1, members(1, &[1, 3]));
    let mut open = rules(2);
    (open.invite, open.admins) = (Who::Members, vec![]);
    r.accept(&sign(open, ROOM), NOW).unwrap();
    for n in 0..MAX_INVITES_OF_MEMBER as u32 {
        let key_ = numbered(n);
        r.accept(&invite_by(&key(3), &key_, NOW + DAY), NOW).unwrap();
        let again = Join::new(id(ROOM), key_.id(), &key(3), "x", &address(3));
        let again = Signed::new(again, &key_).unwrap().into_envelope();
        assert_eq!(r.accept(&again, NOW), Err(Refused::AlreadyIn));
    }
    assert_eq!(r.merge_joins(&id(ROOM), &key(ROOM), NOW), Ok(None));
}

/// However full its lists are, a room can be changed.
#[test]
fn no_limit_prevents_a_change() {
    let made_up = |n: u32| Id::from_bytes(*numbered(n).id().as_bytes());
    let mut list = members(1, &[1, 2, 3, 4]);
    list.closed_invites = (0..MAX_CLOSED_INVITES as u32).map(made_up).collect();
    list.removed = (5000..5000 + MAX_REMOVED as u32).map(made_up).collect();
    let first = list.removed[0];
    let mut r = rooms(1, list);
    r.accept(&sign(invite(INVITE), 2), NOW).unwrap();
    r.accept(&sign(join(INVITE, 5), INVITE), NOW).unwrap();
    r.accept(&sign(invite(0x41), 2), NOW).unwrap();

    let docs = r.remove(&id(ROOM), &key(2), &id(3), NOW).unwrap();
    accept_all(&mut r, &docs, NOW);
    let doc = r.close_invite(&id(ROOM), &key(2), &id(0x41), NOW).unwrap();
    r.accept(&doc, NOW).unwrap();
    assert_eq!(peers(&r, NOW), [2, 4, 5]);
    let list = r.room(&id(ROOM)).unwrap().member_list().unwrap();
    assert!(list.removed.contains(&id(3)) && !list.removed.contains(&first));
    assert_eq!(list.closed_invites.len(), MAX_CLOSED_INVITES);
    assert!(list.closed_invites.contains(&id(0x41)));

    let change = RulesChange {
        invite: Some(Who::Owner),
        ..Default::default()
    };
    let docs = r.change_rules(&key(ROOM), change, NOW).unwrap();
    accept_all(&mut r, &docs, NOW);
    r.renew(&id(ROOM), &key(2), NOW).unwrap();
}

#[test]
fn a_list_near_the_largest_size_can_be_changed() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    let mut list = members(2, &[1, 2, 3]);
    let ids: Vec<Id> = (0..245).map(|n| numbered(n).id()).collect();
    for (n, id) in ids.iter().enumerate() {
        let mut m = member(1);
        let given = Address::sign(&key(ADDRESS), id, [10, 213, 90, 1 + n as u8].into());
        (m.id, m.ip, m.ip_sig) = (*id, given.ip, given.ip_sig);
        list.members.push(m);
    }
    list.closed_invites = (5000..5900).map(|n| numbered(n).id()).collect();
    // `only` fills it up to the brim.
    let size = |l: &Members| Signed::new(l.clone(), &key(ROOM)).map(|_| ());
    for at in 3..list.members.len() {
        let others = ids.iter().filter(|id| **id != list.members[at].id);
        let mut only: Vec<Id> = others.copied().collect();
        list.members[at].only = Some(only.clone());
        if size(&list).is_ok() {
            continue;
        }
        while size(&list).is_err() {
            only.pop();
            list.members[at].only = Some(only.clone());
        }
        break;
    }
    assert!(size(&list).is_ok());
    r.accept(&sign(list, ROOM), NOW).unwrap();
    r.accept(&sign(invite(INVITE), 2), NOW).unwrap();
    r.accept(&sign(join(INVITE, 5), INVITE), NOW).unwrap();
    // The join has no room, but does not stand in the way.
    assert_eq!(
        r.merge_joins(&id(ROOM), &key(2), NOW).err(),
        Some(Refused::TooLarge)
    );
    let doc = r.close_invite(&id(ROOM), &key(2), &id(0x77), NOW).unwrap();
    r.accept(&doc, NOW).unwrap();
    let docs = r.remove(&id(ROOM), &key(2), &id(3), NOW).unwrap();
    accept_all(&mut r, &docs, NOW);
    assert_eq!(peers(&r, NOW), [2, 5]);
}

#[test]
fn a_list_can_be_built_without_a_join() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    for (n, device) in [(0x40, 4), (0x41, 5)] {
        r.accept(&sign(invite(n), 2), NOW).unwrap();
        r.accept(&sign(join(n, device), n), NOW).unwrap();
    }
    let without = r.without_joins(&id(ROOM), [id(0x40)].into());
    let docs = without.remove(&id(ROOM), &key(2), &id(3), NOW).unwrap();
    accept_all(&mut r, &docs, NOW);
    assert_eq!(peers(&r, NOW), [2, 5]);
    assert_eq!(r.accept(&sign(join(0x40, 4), 0x40), NOW), Err(Refused::Closed));
}

#[test]
fn leaving_a_room_frees_what_it_introduced() {
    let mut r = Rooms::new(keys(), id(1), address(1)).unwrap();
    let mut squatter = members(1, &[1, 5]);
    let same = address_at(5, ip(2));
    (squatter.members[1].ip, squatter.members[1].ip_sig) = (same.ip, same.ip_sig);
    other_room(&mut r, squatter);
    r.add_room(id(ROOM)).unwrap();
    let docs = [
        sign(room_doc(1), ROOM),
        sign(rules(1), ROOM),
        sign(members(4, &[1, 2]), ROOM),
    ];
    accept_all(&mut r, &docs, NOW);
    assert_eq!(peers(&r, NOW), [5]);
    r.leave(&id(OTHER)).unwrap();
    assert_eq!(peers(&r, NOW), [2]);

    // Versions seen before leaving still count after coming back.
    r.leave(&id(ROOM)).unwrap();
    let mut r = Rooms::restore(&r.save(), keys(), id(1)).unwrap();
    assert_eq!(r.accept(&docs[0], NOW), Err(Refused::UnknownRoom));
    r.add_room(id(ROOM)).unwrap();
    accept_all(&mut r, &docs[..2], NOW);
    assert_eq!(
        r.accept(&sign(members(3, &[1, 2]), ROOM), NOW),
        Err(Refused::Older)
    );
    assert_eq!(
        r.accept(&sign(members(4, &[1, 3]), ROOM), NOW),
        Err(Refused::Conflict)
    );
    r.accept(&docs[2], NOW).unwrap();
    assert_eq!(peers(&r, NOW), [2]);
}

#[test]
fn a_full_room_and_too_many_rooms() {
    let mut list = members(1, &[1, 2]);
    for n in 0..247u32 {
        let mut m = member(1);
        m.id = alan_core::Id::from_bytes(
            [[7; 28].as_slice(), &n.to_be_bytes()]
                .concat()
                .try_into()
                .unwrap(),
        );
        let given = Address::sign(&key(ADDRESS), &m.id, [10, 213, 80, 1 + n as u8].into());
        (m.ip, m.ip_sig) = (given.ip, given.ip_sig);
        list.members.push(m);
    }
    let mut r = rooms(1, list);
    for (n, expected) in [(4, Ok(())), (5, Err(Refused::Full))] {
        r.accept(&sign(invite(0x40 + n), 2), NOW).unwrap();
        let result = r.accept(&sign(join(0x40 + n, n), 0x40 + n), NOW);
        assert_eq!(result.map(|_| ()), expected);
    }
    for n in 1..MAX_ROOMS as u8 {
        r.add_room(alan_core::Id::from_bytes([n; 32])).unwrap();
    }
    assert_eq!(r.add_room(id(3)), Err(Refused::Limit));
}

#[test]
fn bans_and_switches() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    other_room(&mut r, members(1, &[1, 3, 4]));
    assert_eq!(peers(&r, NOW), [2, 3, 4]);
    assert_eq!(r.access(NOW).peers[&id(3)].rooms.len(), 2);
    assert_eq!(r.lan_room(LanRoom::Automatic), None);
    assert_eq!(r.lan_room(LanRoom::Room(id(OTHER))), Some(id(OTHER)));

    r.switch(&id(OTHER), false).unwrap();
    assert_eq!(peers(&r, NOW), [2, 3]);
    assert_eq!(r.lan_room(LanRoom::Automatic), Some(id(ROOM)));
    assert_eq!(r.lan_room(LanRoom::Nobody), None);
    // A choice that is off does not fall back to another room.
    assert_eq!(r.lan_room(LanRoom::Room(id(OTHER))), None);

    let ban = |version, banned: &[u8]| {
        let banned = banned.iter().map(|n| id(*n)).collect();
        let registry = Registry {
            version,
            creators: vec![],
            banned,
            names: Default::default(),
        };
        sign(registry, ALAN)
    };
    r.accept(&ban(1, &[2]), NOW).unwrap();
    assert_eq!(peers(&r, NOW), [3]);
    assert_eq!(
        r.accept(&sign(members(2, &[1, 2, 3]), 2), NOW),
        Err(Refused::Banned)
    );
    r.accept(&ban(2, &[1]), NOW).unwrap();
    assert_eq!(peers(&r, NOW), [0u8; 0]);
}

#[test]
fn stored_state_is_checked() {
    let mut r = rooms(1, members(3, &[1, 2, 3]));
    r.accept(&sign(invite(INVITE), 2), NOW).unwrap();
    r.accept(&sign(join(INVITE, 4), INVITE), NOW).unwrap();
    let saved = r.save();
    let other = RootKeys {
        address: id(3),
        ..keys()
    };
    let restored = Rooms::restore(&saved, keys(), id(1)).unwrap();
    assert_eq!(restored, r);
    assert_eq!(Rooms::restore(&saved, keys(), id(2)), Err(Refused::Damaged));
    assert_eq!(Rooms::restore(&saved, other, id(1)), Err(Refused::Damaged));
    assert_eq!(Rooms::restore(b"{}", keys(), id(1)), Err(Refused::Damaged));
    let text = String::from_utf8(saved).unwrap();
    let altered = text.replacen("\"version\":3", "\"version\":2", 1);
    assert_ne!(altered, text);
    assert_eq!(
        Rooms::restore(altered.as_bytes(), keys(), id(1)),
        Err(Refused::Damaged)
    );
    let mut restored = restored;
    assert_eq!(
        restored.accept(&sign(members(2, &[1, 2]), ROOM), NOW),
        Err(Refused::Older)
    );
}

#[test]
fn names_that_look_alike_are_marked() {
    let mut list = members(1, &[1, 2, 3, 4]);
    for (m, name) in list.members.iter_mut().zip(["Vlad", "Vlаd", "Ana", "Dan"]) {
        m.name = name.into(); // the second has a Cyrillic а
    }
    let r = rooms(1, list);
    let marked: Vec<_> = r
        .members(r.room(&id(ROOM)).unwrap())
        .iter()
        .map(|m| m.look_alike)
        .collect();
    assert_eq!(marked, [true, true, false, false]);
}

#[test]
fn builders_refuse_what_others_would_refuse() {
    let r = rooms(1, members(1, &[1, 2, 3]));
    let room = id(ROOM);
    let name = |by, name: &str, who| r.set_name_entry(&room, &key(by), name, Some(id(who)), NOW);
    assert!(name(2, "minecraft", 3).is_ok());
    assert_eq!(name(3, "minecraft", 3).err(), Some(Refused::NotAllowed));
    assert_eq!(name(2, "Mine craft", 3).err(), Some(Refused::BadName));
    assert_eq!(name(2, "minecraft", 7).err(), Some(Refused::NotAMember));
    let change = |by, change| r.change_rules(&key(by), change, NOW).err();
    let relays = RulesChange {
        relays: Some(vec!["nonsense".into()]),
        ..Default::default()
    };
    assert_eq!(change(ROOM, relays), Some(Refused::BadRelay));
    assert_eq!(change(2, RulesChange::default()), Some(Refused::UnknownRoom));
    let (doc, _) = r.invite(&room, &key(2), key(INVITE), "x", u64::MAX, NOW).unwrap();
    let expires = match doc.open().unwrap() {
        alan_core::envelope::Document::Invite(i) => i.content().expires,
        _ => unreachable!(),
    };
    assert_eq!(expires, NOW + MAX_VALIDITY);
}
