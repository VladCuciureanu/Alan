//! Who may do what in a room. `tests/vectors.rs` holds further cases, one document each.

mod common;

use alan_core::{
    Id, Refused, RulesChange, Secret,
    addresses::{address, home},
    code::Code,
    documents::{Invite, Join, MAX_CLOSED_INVITES, MAX_REMOVED, Member, Members, Who},
    envelope::{Envelope, Signed, seal},
    rooms::{Change, LanRoom, MAX_INVITES_OF_MEMBER, MAX_ROOMS, MAX_VALIDITY, Right, Rooms, Warning},
};
use alan_core::{RoomSecret, documents::Site, sealed::Kind};
use common::*;
use data_encoding::BASE64;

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
    rooms.add_room(id(OTHER), desk()).unwrap();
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
    let mut owner = Rooms::new(&key(1));
    let new = owner
        .new_room(&key(ROOM), &desk(), "treehouse", "Vlad", NOW, &mut dice(1))
        .unwrap();
    owner.add_room(new.id, desk()).unwrap();
    accept_all(&mut owner, &[new.room, new.rules, new.members], NOW);
    let invite_ = |rooms: &Rooms, by: u8, n: u8| {
        rooms
            .invite(&id(ROOM), &key(by), key(n), "", DAY, NOW, &mut dice(n))
            .map(|(doc, code)| (doc, code.encode()))
    };
    let (doc, code) = invite_(&owner, ROOM, INVITE).unwrap();
    owner.accept(&doc, NOW).unwrap();

    // The friend knows the code and what the service or a member passes on.
    let code = alan_core::code::InviteCode::parse(&code).unwrap();
    let mut friend = Rooms::new(&key(2));
    friend.add_room(code.room, code.desk.clone()).unwrap();
    accept_all(&mut friend, &owner.room(&id(ROOM)).unwrap().documents(), NOW);
    assert_eq!(peers(&friend, NOW), [0u8; 0]);
    let (join, secret) = code.join(&doc, &key(2), "Ana", false, &mut dice(2)).unwrap();
    friend.know_secret(secret).unwrap();
    assert_eq!(friend.room(&id(ROOM)).unwrap().name(), "treehouse");
    assert!(friend.accept(&join, NOW).unwrap().changed);
    assert!(!friend.accept(&join, NOW).unwrap().changed);
    assert_eq!(peers(&friend, NOW), [1]);
    assert_eq!(peers(&owner, NOW), [0u8; 0]);
    owner.accept(&join, NOW).unwrap();
    assert_eq!(peers(&owner, NOW), [2]);

    // A plain member may neither invite nor merge.
    assert_eq!(invite_(&friend, 2, 0x22).err(), Some(Refused::NotAllowed));
    assert_eq!(
        friend.merge_joins(&id(ROOM), &key(2), NOW, &mut dice(9)),
        Err(Refused::NotAllowed)
    );

    // Making the friend an admin writes the join into the list as well.
    let change = RulesChange {
        admins: Some(vec![id(2)]),
        ..Default::default()
    };
    let docs = owner.change_rules(&key(ROOM), change, NOW, &mut dice(9)).unwrap();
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
    let (join, _) = code.join(&doc, &key(3), "Dan", true, &mut dice(3)).unwrap();
    friend.accept(&join, NOW).unwrap();
    let list = friend
        .merge_joins(&id(ROOM), &key(2), NOW, &mut dice(9))
        .unwrap()
        .unwrap();
    // The owner, who was away, has not seen the invite and gets only the list.
    owner.accept(&list, NOW).unwrap();
    friend.accept(&list, NOW).unwrap();
    assert_eq!(peers(&owner, NOW), [2, 3]);
    assert_eq!(
        friend.merge_joins(&id(ROOM), &key(2), NOW, &mut dice(9)),
        Ok(None)
    );
    for rooms in [&owner, &friend] {
        assert_eq!(names(rooms), ["Vlad", "Ana", "Dan"]);
    }
}

#[test]
fn removing() {
    let mut r = rooms(1, members(1, &[1, 2, 3, 4]));
    let room = id(ROOM);
    let mut only = members(2, &[1, 2, 3, 4]);
    only.members[3].only = Some(vec![id(1), id(3)]);
    only.sites = sites(2, &[site("game", 3)]);
    r.accept(&sign(only, ROOM), NOW).unwrap();

    assert_eq!(
        r.remove(&room, &key(3), &id(4), NOW, &mut dice(9)).err(),
        Some(Refused::NotAllowed)
    );
    assert_eq!(
        r.remove(&room, &key(2), &id(1), NOW, &mut dice(9)).err(),
        Some(Refused::Protected)
    );
    assert_eq!(
        r.remove(&room, &key(2), &id(2), NOW, &mut dice(9)).err(),
        Some(Refused::Protected)
    );
    assert_eq!(
        r.remove(&room, &key(2), &id(7), NOW, &mut dice(9)).err(),
        Some(Refused::NotAMember)
    );

    let docs = r.remove(&room, &key(2), &id(3), NOW, &mut dice(9)).unwrap();
    accept_all(&mut r, &docs, NOW);
    assert_eq!(peers(&r, NOW), [2, 4]);
    let list = r.room(&room).unwrap().member_list().unwrap();
    assert_eq!(list.sites, None);
    assert_eq!(list.members.last().unwrap().only, Some(vec![id(1)]));

    // Back only after an admin allows it, and with a new invite.
    r.accept(&sign(invite(INVITE), 2), NOW).unwrap();
    let back = sign(join(INVITE, 3), INVITE);
    assert_eq!(r.accept(&back, NOW), Err(Refused::Removed));
    let list = r.readmit(&room, &key(2), &id(3), NOW, &mut dice(9)).unwrap();
    r.accept(&list, NOW).unwrap();
    assert_eq!(peers(&r, NOW), [2, 4]);
    r.accept(&back, NOW).unwrap();
    assert_eq!(peers(&r, NOW), [2, 3, 4]);

    // The room key removes an admin, who loses that role with it.
    let docs = r.remove(&room, &key(ROOM), &id(2), NOW, &mut dice(10)).unwrap();
    assert_eq!(docs.len(), 2);
    accept_all(&mut r, &docs, NOW);
    let known = r.room(&room).unwrap();
    assert!(!r.may(known, &id(2), Right::SignMembers));
    assert!(known.rules().unwrap().admins.is_empty());

    // The creator's place goes to another device first.
    assert_eq!(
        r.remove(&room, &key(ROOM), &id(1), NOW, &mut dice(9)).err(),
        Some(Refused::Protected)
    );
    let doc = r.change_creator(&key(ROOM), id(4), NOW).unwrap();
    r.accept(&doc, NOW).unwrap();
    let docs = r.remove(&room, &key(ROOM), &id(1), NOW, &mut dice(11)).unwrap();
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
    let docs = r.change_rules(&key(ROOM), change, NOW, &mut dice(9)).unwrap();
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

    let docs = r.remove(&id(ROOM), &key(2), &id(3), NOW, &mut dice(9)).unwrap();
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
        r.close_invite(&id(ROOM), &key(3), &id(0x40), NOW, &mut dice(9))
            .err(),
        Some(Refused::NotAllowed)
    );
    let doc = r
        .close_invite(&id(ROOM), &key(2), &id(0x40), NOW, &mut dice(9))
        .unwrap();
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
    let restored = Rooms::restore(&r.save(), &key(1)).unwrap();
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
        let doc = r
            .close_invite(&id(ROOM), &key(2), &id(n), start, &mut dice(9))
            .unwrap();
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
        let doc = r.renew(&id(ROOM), &key(2), now, &mut dice(9)).unwrap();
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
    let doc = r.renew(&id(ROOM), &key(2), end, &mut dice(9)).unwrap();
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
    m.sites = sites(version.min(9), &[site("bank", 2)]);
    with_secret(m, 1)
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
    let mut r = Rooms::new(&key(3));
    r.add_room(id(ROOM), desk()).unwrap();
    accept_all(&mut r, &[sign(room_doc(1), ROOM), sign(rules(1), ROOM)], NOW);
    assert!(r.accept(&list(NOW, &[1, 2, 3]), NOW).unwrap().held);
    assert!(r.accept_confirmed(&list(4, &[1, 2, 3]), NOW).unwrap().changed);

    // The room key may skip, and whatever it signs is newer than what an admin made up.
    let mut r = fresh();
    r.accept(&list(NOW, &[1, 2, 3]), NOW).unwrap();
    let docs = r
        .remove(&id(ROOM), &key(ROOM), &id(2), NOW, &mut dice(9))
        .unwrap();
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
    let docs = r
        .remove(&id(ROOM), &key(ROOM), &id(2), NOW, &mut dice(9))
        .unwrap();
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
        .invite(&id(ROOM), &key(3), key(0x41), "", 30 * DAY, NOW, &mut dice(8))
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
    let set = |by, who, only| r.set_only(&id(ROOM), &key(by), &id(who), only, NOW, &mut dice(9));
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
    let set = |r: &Rooms, by, who, is| r.set_machine(&id(ROOM), &key(by), &id(who), is, NOW, &mut dice(9));
    let list = set(&r, 2, 3, true).unwrap();
    r.accept(&list, NOW).unwrap();
    assert!(machine(&r, 5) && machine(&r, 3) && !machine(&r, 2));
    let list = set(&r, 2, 3, false).unwrap();
    r.accept(&list, NOW).unwrap();
    assert!(!machine(&r, 3));
    assert_eq!(set(&r, 3, 3, true).err(), Some(Refused::NotAllowed));
    assert_eq!(set(&r, 2, 7, true).err(), Some(Refused::NotAMember));
}

fn known_as(device: &Secret, ip_n: u8) -> Member {
    let id = device.id();
    Member {
        ip_n,
        ..member_named(id, &id.to_string()[..8])
    }
}

/// The members 1 and 2, and these.
fn with(version: u64, more: &[Member]) -> Members {
    let mut list = members(version, &[1, 2]);
    list.members.extend_from_slice(more);
    list
}

fn joined(invite: u8, device: &Secret) -> Envelope {
    sign(join_named(id(invite), device, "new"), invite)
}

#[test]
fn an_address_cannot_be_made_up() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    assert_eq!(r.ip(), home(&id(1)));
    // An admin can only choose among the addresses of the device itself.
    let five = known_as(&key(5), 200);
    let mut list = members(2, &[1, 2, 3]);
    list.members.push(five);
    r.accept(&sign(list, 2), NOW).unwrap();
    let access = r.access(NOW);
    assert_eq!(access.peers[&id(5)].ip, address(&id(5), 200));
    assert_eq!(access.peers[&id(3)].ip, home(&id(3)));

    // An older member's place cannot be taken by listing somebody with the same address.
    let [a, b] = twins();
    let both = with(1, &[known_as(&a, 0), known_as(&b, 0)]);
    let result = Signed::new(both, &key(ROOM));
    assert_eq!(result.err(), Some(Refused::Duplicate));
}

#[test]
fn in_a_room_the_one_who_joins_gives_way() {
    let [old, new] = twins();
    let mut r = rooms(1, with(1, &[known_as(&old, 0)]));
    r.accept(&sign(invite(INVITE), 2), NOW).unwrap();
    // Already before an admin signs, and the owner is told.
    let change = r.accept(&joined(INVITE, &new), NOW).unwrap();
    assert_eq!(change.warnings, []);
    let ips = |r: &Rooms| [&old, &new].map(|d| r.access(NOW).peers[&d.id()].ip);
    let expected = [home(&old.id()), address(&new.id(), 1)];
    assert_eq!(ips(&r), expected);
    let list = r
        .merge_joins(&id(ROOM), &key(2), NOW, &mut dice(9))
        .unwrap()
        .unwrap();
    r.accept(&list, NOW).unwrap();
    let numbers = |r: &Rooms| {
        let list = r.room(&id(ROOM)).unwrap().member_list().unwrap();
        [&old, &new].map(|d| list.get(&d.id()).map(|m| m.ip_n))
    };
    assert_eq!((numbers(&r), ips(&r)), ([Some(0), Some(1)], expected));

    // It keeps that address when the other one is gone.
    let docs = r
        .remove(&id(ROOM), &key(2), &old.id(), NOW, &mut dice(9))
        .unwrap();
    accept_all(&mut r, &docs, NOW);
    assert_eq!(numbers(&r), [None, Some(1)]);
    assert_eq!(r.access(NOW).peers[&new.id()].ip, expected[1]);
}

#[test]
fn two_who_join_at_once_end_with_the_same_addresses_everywhere() {
    let [a, b] = twins();
    // Two admins see the joins in another order, and both sign.
    let mut start = rules(2);
    start.admins = vec![id(2), id(3)];
    let device = |me, order: [(u8, &Secret); 2]| {
        let mut r = rooms(me, members(1, &[1, 2, 3]));
        r.accept(&sign(start.clone(), ROOM), NOW).unwrap();
        for n in [0x40, 0x41] {
            r.accept(&sign(invite(n), 2), NOW).unwrap();
        }
        for (at, (invite, device)) in (0..).zip(order) {
            r.accept(&joined(invite, device), NOW + at).unwrap();
        }
        r
    };
    let mut one = device(2, [(0x40, &a), (0x41, &b)]);
    let mut other = device(3, [(0x41, &b), (0x40, &a)]);
    let [first, second] = [(&one, 2), (&other, 3)].map(|(r, by)| {
        let list = r.merge_joins(&id(ROOM), &key(by), NOW + 9, &mut dice(9)).unwrap();
        list.unwrap()
    });
    let mut third = device(1, [(0x41, &b), (0x40, &a)]);
    // The service took the first, so the second is made anew on top of it.
    for r in [&mut one, &mut other, &mut third] {
        r.accept(&first, NOW + 9).unwrap();
        assert_eq!(r.accept(&second, NOW + 9), Err(Refused::Conflict));
        assert_eq!(
            r.merge_joins(&id(ROOM), &key(ROOM), NOW + 9, &mut dice(9)),
            Ok(None)
        );
        let ip = |d: &Secret| r.access(NOW + 9).peers[&d.id()].ip;
        assert_eq!([ip(&a), ip(&b)], [home(&a.id()), address(&b.id(), 1)]);
    }
}

#[test]
fn nobody_moves_a_member() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    let mut moved = members(2, &[1, 2, 3]);
    moved.members[2].ip_n = 1;
    for by in [2, ROOM] {
        let result = r.accept(&sign(moved.clone(), by), NOW);
        assert_eq!(result, Err(Refused::NotAllowed));
    }
    let mut own = members(2, &[1, 2, 3]);
    own.members[1].ip_n = 1;
    assert_eq!(r.accept(&sign(own, 2), NOW), Err(Refused::NotAllowed));
    // Where versions are missing, the member may have been away in between. Here nothing changes.
    moved.version = 4;
    assert!(r.accept_confirmed(&sign(moved, 2), NOW).unwrap().changed);
    assert_eq!(r.access(NOW).peers[&id(3)].ip, home(&id(3)));
}

/// Somebody looks for a key with the address of a friend, or of this device, and gets into another room with it.
#[test]
fn between_rooms_the_one_known_first_keeps_the_address() {
    let [friend, thief] = twins();
    let ip = |r: &Rooms, d: &Secret| r.access(NOW).peers[&d.id()].ip;
    let mut r = rooms(1, with(1, &[known_as(&friend, 0)]));
    let change = other_room(&mut r, with(1, &[known_as(&thief, 0)]));
    let elsewhere = address(&thief.id(), 1);
    let expected = Warning::AddressTaken {
        id: thief.id(),
        ip: elsewhere,
    };
    assert_eq!(change.warnings, [expected]);
    assert_eq!((ip(&r, &friend), ip(&r, &thief)), (home(&friend.id()), elsewhere));

    // The same after a restart, after a switch, and after a new list of the other room, which tells it only once.
    let mut r = Rooms::restore(&r.save(), &key(1)).unwrap();
    r.switch(&id(ROOM), false).unwrap();
    assert_eq!(ip(&r, &thief), elsewhere);
    r.switch(&id(ROOM), true).unwrap();
    let mut list = with(2, &[known_as(&thief, 0)]);
    list.room = id(OTHER);
    let change = r.accept(&sign(list, OTHER), NOW).unwrap();
    assert_eq!(change.warnings, []);
    assert_eq!((ip(&r, &friend), ip(&r, &thief)), (home(&friend.id()), elsewhere));

    // Also when the friend is gone, until the other one was gone too.
    r.leave(&id(ROOM)).unwrap();
    assert_eq!(ip(&r, &thief), elsewhere);
    r.leave(&id(OTHER)).unwrap();
    let mut list = with(3, &[known_as(&thief, 0)]);
    list.room = id(OTHER);
    let docs = [sign(rules(1), ROOM), sign(room_doc(1), ROOM)];
    r.add_room(id(ROOM), desk()).unwrap();
    accept_all(&mut r, &docs, NOW);
    let back = with(5, &[known_as(&thief, 0)]);
    r.accept(&sign(back, ROOM), NOW).unwrap();
    assert_eq!(ip(&r, &thief), home(&thief.id()));
}

#[test]
fn nobody_gets_the_address_of_this_device() {
    let [me, thief] = twins();
    let mut r = Rooms::new(&me);
    r.add_room(id(ROOM), desk()).unwrap();
    // The thief was there first, so this device has another number in the room, but not for itself.
    let list = with(1, &[known_as(&thief, 0), known_as(&me, 1)]);
    let docs = [sign(room_doc(1), ROOM), sign(rules(1), ROOM), sign(list, ROOM)];
    accept_all(&mut r, &docs, NOW);
    let r = Rooms::restore(&r.save(), &me).unwrap();
    let access = r.access(NOW);
    assert_eq!(access.ip, home(&me.id()));
    assert_eq!(access.peers[&thief.id()].ip, address(&thief.id(), 1));
    let shown = r.members(r.room(&id(ROOM)).unwrap());
    let mine = shown.iter().find(|m| m.id == me.id()).unwrap();
    assert_eq!(mine.ip, home(&me.id()));
}

#[test]
fn a_stored_table_with_a_stolen_address_is_damaged() {
    let [friend, thief] = twins();
    let mut r = rooms(1, with(1, &[known_as(&friend, 0)]));
    other_room(&mut r, with(1, &[known_as(&thief, 0)]));
    let saved = String::from_utf8(r.save()).unwrap();
    let restore = |text: &str| Rooms::restore(text.as_bytes(), &key(1));
    assert_eq!(restore(&saved), Ok(r));
    let elsewhere = address(&thief.id(), 1).to_string();
    for ip in [home(&thief.id()), home(&id(1)), [10, 213, 9, 9].into()] {
        let altered = saved.replace(&elsewhere, &ip.to_string());
        assert_ne!(altered, saved);
        assert_eq!(restore(&altered), Err(Refused::Damaged));
    }
}

fn numbered(n: u32) -> Secret {
    let mut bytes = [7u8; 32];
    bytes[..4].copy_from_slice(&n.to_be_bytes());
    Secret::from_bytes(&bytes)
}

fn invite_by(by: &Secret, invite: &Secret, expires: u64) -> Envelope {
    let doc = Invite {
        invite: invite.id(),
        expires,
        label: None,
        ..self::invite(INVITE)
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
        let again = join_named(key_.id(), &key(3), "x");
        let again = Signed::new(again, &key_).unwrap().into_envelope();
        assert_eq!(r.accept(&again, NOW), Err(Refused::AlreadyIn));
    }
    assert_eq!(r.merge_joins(&id(ROOM), &key(ROOM), NOW, &mut dice(9)), Ok(None));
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

    let docs = r.remove(&id(ROOM), &key(2), &id(3), NOW, &mut dice(9)).unwrap();
    accept_all(&mut r, &docs, NOW);
    let doc = r
        .close_invite(&id(ROOM), &key(2), &id(0x41), NOW, &mut dice(9))
        .unwrap();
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
    let docs = r.change_rules(&key(ROOM), change, NOW, &mut dice(9)).unwrap();
    accept_all(&mut r, &docs, NOW);
    r.renew(&id(ROOM), &key(2), NOW, &mut dice(9)).unwrap();
}

#[test]
fn a_list_near_the_largest_size_can_be_changed() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    let mut list = members(2, &[1, 2, 3]);
    let ids: Vec<Id> = (0..245).map(|n| numbered(n).id()).collect();
    for (n, id) in ids.iter().enumerate() {
        let mut m = member(1);
        (m.id, m.ip_n) = (*id, n as u8);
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
        r.merge_joins(&id(ROOM), &key(2), NOW, &mut dice(9)).err(),
        Some(Refused::TooLarge)
    );
    let doc = r
        .close_invite(&id(ROOM), &key(2), &id(0x77), NOW, &mut dice(9))
        .unwrap();
    r.accept(&doc, NOW).unwrap();
    let docs = r.remove(&id(ROOM), &key(2), &id(3), NOW, &mut dice(9)).unwrap();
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
    let docs = without
        .remove(&id(ROOM), &key(2), &id(3), NOW, &mut dice(9))
        .unwrap();
    accept_all(&mut r, &docs, NOW);
    assert_eq!(peers(&r, NOW), [2, 5]);
    assert_eq!(r.accept(&sign(join(0x40, 4), 0x40), NOW), Err(Refused::Closed));
}

#[test]
fn leaving_a_room_forgets_its_members() {
    let mut r = Rooms::new(&key(1));
    other_room(&mut r, members(1, &[1, 5]));
    r.add_room(id(ROOM), desk()).unwrap();
    let docs = [
        sign(room_doc(1), ROOM),
        sign(rules(1), ROOM),
        sign(members(4, &[1, 2]), ROOM),
    ];
    accept_all(&mut r, &docs, NOW);
    assert_eq!(peers(&r, NOW), [2, 5]);
    r.leave(&id(OTHER)).unwrap();
    assert_eq!(peers(&r, NOW), [2]);

    // Versions seen before leaving still count after coming back.
    r.leave(&id(ROOM)).unwrap();
    let mut r = Rooms::restore(&r.save(), &key(1)).unwrap();
    assert_eq!(r.accept(&docs[0], NOW), Err(Refused::UnknownRoom));
    r.add_room(id(ROOM), desk()).unwrap();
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
        list.members.push(m);
    }
    let mut r = rooms(1, list);
    for (n, expected) in [(4, Ok(())), (5, Err(Refused::Full))] {
        r.accept(&sign(invite(0x40 + n), 2), NOW).unwrap();
        let result = r.accept(&sign(join(0x40 + n, n), 0x40 + n), NOW);
        assert_eq!(result.map(|_| ()), expected);
    }
    for n in 1..MAX_ROOMS as u8 {
        r.add_room(alan_core::Id::from_bytes([n; 32]), desk()).unwrap();
    }
    assert_eq!(r.add_room(id(3), desk()), Err(Refused::Limit));
}

#[test]
fn switches() {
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
}

#[test]
fn stored_state_is_checked() {
    let mut r = rooms(1, members(3, &[1, 2, 3]));
    r.accept(&sign(invite(INVITE), 2), NOW).unwrap();
    r.accept(&sign(join(INVITE, 4), INVITE), NOW).unwrap();
    let saved = r.save();
    let restored = Rooms::restore(&saved, &key(1)).unwrap();
    assert_eq!(restored, r);
    assert_eq!(Rooms::restore(&saved, &key(2)), Err(Refused::Damaged));
    assert_eq!(Rooms::restore(b"{}", &key(1)), Err(Refused::Damaged));
    let text = String::from_utf8(saved).unwrap();
    let altered = text.replacen("\"version\":3", "\"version\":2", 1);
    assert_ne!(altered, text);
    assert_eq!(Rooms::restore(altered.as_bytes(), &key(1)), Err(Refused::Damaged));
    let mut restored = restored;
    assert_eq!(
        restored.accept(&sign(members(2, &[1, 2]), ROOM), NOW),
        Err(Refused::Older)
    );
}

#[test]
fn names_that_look_alike_are_marked_and_equal_ones_numbered() {
    let mut list = members(1, &[1, 2, 3, 4, 5, 6]);
    // The second has a Cyrillic \u{430}.
    let given = ["Vlad", "Vl\u{430}d", "Ana", "Dan", "Ana", "Ana (2)"];
    for (m, name) in list.members.iter_mut().zip(given) {
        *m = member_named(m.id, name);
    }
    let r = rooms(1, list);
    let shown = r.members(r.room(&id(ROOM)).unwrap());
    let marked: Vec<_> = shown.iter().map(|m| m.look_alike).collect();
    assert_eq!(marked, [true, true, false, false, false, false]);
    assert_eq!(
        names(&r),
        ["Vlad", "Vl\u{430}d", "Ana", "Dan", "Ana (3)", "Ana (2)"]
    );
}

/// Every Alan checks what he opens, and nobody refuses a list for it.
#[test]
fn what_is_sealed_is_checked_but_not_refused() {
    let long = "a".repeat(33);
    let mut list = members(1, &[1, 2, 3, 4]);
    for (m, name) in list.members.iter_mut().zip(["a\u{202e}b", "", &long, "x\ny"]) {
        *m = member_named(m.id, name);
    }
    let bad = [
        site("Bad", 2),
        site("a.b", 2),
        site("gone", 7),
        site("good", 2),
        site("good", 3),
    ];
    list.sites = sites(1, &[&bad[..], &[site("good", 1)]].concat());
    let mut r = rooms(1, list);
    let start = |n| id(n).to_string()[..8].to_string();
    assert_eq!(names(&r), [1, 2, 3, 4].map(start));
    // One id twice counts once.
    let shown: Vec<_> = r.sites()[&id(ROOM)].iter().map(|s| s.full.clone()).collect();
    assert_eq!(shown, ["good.treehouse"]);

    let mut odd = rules(2);
    let relays = ["ftp://a.example", "https://relay.example"];
    odd.about = secret(0)
        .seal(Kind::About, None, 2, &about("UPPER", &relays), &mut dice(1))
        .unwrap();
    r.accept(&sign(odd, ROOM), NOW).unwrap();
    let room = r.room(&id(ROOM)).unwrap();
    assert_eq!(
        (room.name().as_str(), room.relays()),
        ("room", vec![relays[1].to_string()])
    );
}

#[test]
fn a_sealed_text_opens_only_in_its_place() {
    let s = secret(0);
    let text = sealed(Kind::Name, Some(id(3)), 5, "Ana");
    let open = |s: &RoomSecret, kind, about: u8, text: &str| s.open::<String>(kind, Some(&id(about)), text);
    assert_eq!(open(&s, Kind::Name, 3, &text).as_deref(), Some("Ana"));
    assert_eq!(open(&s, Kind::Name, 4, &text), None);
    assert_eq!(open(&s, Kind::JoinName, 3, &text), None);
    assert_eq!(open(&secret(1), Kind::Name, 3, &text), None);
    let elsewhere = RoomSecret::new(id(OTHER), [0x70; 32]);
    assert_eq!(open(&elsewhere, Kind::Name, 3, &text), None);
    // Every byte counts: secret, version, nonce and content.
    let bytes = BASE64.decode(text.as_bytes()).unwrap();
    for at in 0..bytes.len() {
        let mut altered = bytes.clone();
        altered[at] ^= 1;
        assert_eq!(
            open(&s, Kind::Name, 3, &BASE64.encode(&altered)),
            None,
            "byte {at}"
        );
    }
    // Names of 1 and of 20 letters are equally long to others.
    let length = |name: &str| sealed(Kind::Name, None, 1, name).len();
    assert_eq!(length("A"), length(&"A".repeat(20)));
}

#[test]
fn a_lock_opens_only_for_its_key_and_room() {
    let s = secret(0);
    let lock = s.lock(&id(3), &mut dice(1));
    assert_eq!(key(3).unlock(&id(ROOM), &s.id(), &lock), Some(s.clone()));
    assert_eq!(key(4).unlock(&id(ROOM), &s.id(), &lock), None);
    assert_eq!(key(3).unlock(&id(OTHER), &s.id(), &lock), None);
    assert_eq!(key(3).unlock(&id(ROOM), &secret(1).id(), &lock), None);
    for bad in ["", "x", &lock[4..]] {
        assert_eq!(key(3).unlock(&id(ROOM), &s.id(), bad), None);
    }
    // An id that is no key must not stop a change. Its lock has the right form and opens for nobody.
    let small = Id::from_bytes([0; 32]);
    assert!(alan_core::sealed::check_lock(&s.lock(&small, &mut dice(1))).is_ok());
}

/// What a device learns in the order in which it happens.
#[test]
fn after_a_removal_the_old_secret_opens_nothing_new() {
    let mut owner = rooms(1, members(1, &[1, 2, 3]));
    let mut out = rooms(3, members(1, &[1, 2, 3]));
    let mut stays = rooms(2, members(1, &[1, 2, 3]));
    let docs = owner
        .remove(&id(ROOM), &key(2), &id(3), NOW, &mut dice(1))
        .unwrap();
    accept_all(&mut owner, &docs, NOW);
    let current = |r: &Rooms| r.room(&id(ROOM)).unwrap().current_secret().cloned();
    assert_ne!(current(&owner).unwrap(), secret(0));

    // A new name, a new site and a new relay after that.
    let game = Site {
        short: true,
        ..site("game", 2)
    };
    let named = owner
        .set_site(&id(ROOM), &key(2), game, NOW, &mut dice(2))
        .unwrap();
    owner.accept(&named, NOW).unwrap();
    let change = RulesChange {
        relays: Some(vec!["https://secret.example".into()]),
        name: Some("cabin".into()),
        ..Default::default()
    };
    let changed = owner.change_rules(&key(ROOM), change, NOW, &mut dice(3)).unwrap();
    accept_all(&mut owner, &changed, NOW);
    let all = [docs, vec![named], changed].concat();

    // Whoever was away gets the newest list only.
    accept_all(&mut stays, &[all[2].clone()], NOW);
    assert!(stays.accept_confirmed(&all[1], NOW).unwrap().changed);
    let room = stays.room(&id(ROOM)).unwrap();
    assert_eq!(
        (room.name(), names(&stays)),
        ("cabin".into(), vec!["m1".into(), "m2".into()])
    );
    assert_eq!(stays.sites()[&id(ROOM)][0].full, "game.cabin");

    // The one who was removed, with everything from somewhere else.
    accept_all(&mut out, &[all[2].clone()], NOW);
    out.accept_confirmed(&all[1], NOW).unwrap();
    let room = out.room(&id(ROOM)).unwrap();
    assert_eq!((room.name(), room.relays()), ("room".into(), vec![]));
    assert_eq!(out.sites()[&id(ROOM)], []);
    assert_eq!(current(&out), None);
    // The names of that time are what they knew.
    assert_eq!(names(&out), ["m1", "m2"]);
    let restored = Rooms::restore(&stays.save(), &key(2)).unwrap();
    assert_eq!(restored, stays);
}

#[test]
fn a_removal_without_a_new_secret_is_refused() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    let mut kept = members(2, &[1, 2]);
    for by in [2, ROOM] {
        assert_eq!(r.accept(&sign(kept.clone(), by), NOW), Err(Refused::SameSecret));
    }
    kept.members.push(member(3));
    kept.removed = vec![id(9)];
    assert_eq!(r.accept(&sign(kept, 2), NOW), Err(Refused::SameSecret));
    r.accept(&sign(removed(2, &[1, 2], 3), 2), NOW).unwrap();
}

#[test]
fn an_invite_from_before_a_removal_still_works() {
    let mut owner = rooms(1, members(1, &[1, 2, 3]));
    let (doc, code) = owner
        .invite(&id(ROOM), &key(2), key(INVITE), "label", DAY, NOW, &mut dice(1))
        .unwrap();
    owner.accept(&doc, NOW).unwrap();
    let docs = owner
        .remove(&id(ROOM), &key(2), &id(3), NOW, &mut dice(2))
        .unwrap();
    accept_all(&mut owner, &docs, NOW);

    let (join, old) = code.join(&doc, &key(4), "Dan", false, &mut dice(3)).unwrap();
    assert_eq!(old, secret(0));
    owner.accept(&join, NOW).unwrap();
    assert_eq!(names(&owner), ["m1", "m2", "Dan"]);
    let mut friend = Rooms::new(&key(4));
    friend.add_room(id(ROOM), desk()).unwrap();
    for doc in owner.room(&id(ROOM)).unwrap().documents() {
        friend.accept_confirmed(&doc, NOW).unwrap();
    }
    friend.know_secret(old).unwrap();
    assert_eq!(names(&friend), ["m1", "m2", "Dan"]);
    // Nor does a restart lose it.
    friend = Rooms::restore(&friend.save(), &key(4)).unwrap();
    assert!(friend.room(&id(ROOM)).unwrap().current_secret().is_none());

    let list = owner
        .merge_joins(&id(ROOM), &key(2), NOW, &mut dice(4))
        .unwrap()
        .unwrap();
    for r in [&mut owner, &mut friend] {
        r.accept(&list, NOW).unwrap();
        assert_eq!(names(r), ["m1", "m2", "Dan"]);
        assert!(r.room(&id(ROOM)).unwrap().current_secret().is_some());
    }
}

#[test]
fn the_backup_code_is_enough_to_read_a_room() {
    let mut owner = rooms(1, members(1, &[1, 2, 3]));
    let docs = owner
        .remove(&id(ROOM), &key(2), &id(3), NOW, &mut dice(2))
        .unwrap();
    accept_all(&mut owner, &docs, NOW);
    let code = Code::RoomBackup {
        key: key(ROOM),
        desk: desk(),
    };

    let Ok(Code::RoomBackup { key: room_key, desk }) = Code::parse(&code.encode()) else {
        panic!()
    };
    let mut new_pc = Rooms::new(&key(7));
    new_pc.add_room(room_key.id(), desk).unwrap();
    for doc in owner.room(&id(ROOM)).unwrap().documents() {
        new_pc.accept_confirmed(&doc, NOW).unwrap();
    }
    assert_eq!(new_pc.room(&id(ROOM)).unwrap().name(), "room");
    let list = new_pc.room(&id(ROOM)).unwrap().member_list().unwrap().clone();
    let found = room_key
        .unlock(&list.room, &list.secret, &list.room_lock)
        .unwrap();
    new_pc.know_secret(found).unwrap();
    assert_eq!(new_pc.room(&id(ROOM)).unwrap().name(), "treehouse");
    assert_eq!(names(&new_pc), ["m1", "m2"]);
}

/// An admin who locks nonsense for somebody takes the names from them, but no rights, and the next one repairs nothing by
/// accident: a device that cannot read the room makes a new secret when it writes a list.
#[test]
fn nonsense_in_a_lock_takes_no_rights() {
    let mut list = with_secret(members(1, &[1, 2, 3]), 1);
    list.members[1].lock = secret(1).lock(&id(9), &mut dice(1));
    list.older = None;
    let mut r = rooms(2, list);
    assert_eq!(peers(&r, NOW), [1, 3]);
    assert!(r.room(&id(ROOM)).unwrap().current_secret().is_none());
    let new = r.renew(&id(ROOM), &key(2), NOW, &mut dice(1)).unwrap();
    r.accept(&new, NOW).unwrap();
    assert!(r.room(&id(ROOM)).unwrap().current_secret().is_some());
}

#[test]
fn a_room_has_one_front_desk_for_ever() {
    let mut r = rooms(1, members(1, &[1, 2]));
    let other = alan_core::desk::Desk {
        id: id(0x51),
        ..desk()
    };
    assert_eq!(r.add_room(id(ROOM), other), Err(Refused::OtherDesk));
    let moved = alan_core::desk::Desk {
        address: "https://elsewhere.example".into(),
        ..desk()
    };
    r.add_room(id(ROOM), moved).unwrap();
    assert_eq!(r.room(&id(ROOM)).unwrap().desk(), &desk());
}

/// What a later Alan adds stays in the lists of this one, and changes no right.
#[test]
fn additions_are_carried_over() {
    let mut r = rooms(1, members(1, &[1, 2, 3]));
    let mut newer = members(2, &[1, 2, 3]);
    // As deep as JSON is read at all.
    let deep = (0..120).fold(serde_json::json!(1), |inner, _| serde_json::json!([inner]));
    newer.more.insert("deep".into(), deep);
    newer.more.insert("colour".into(), "blue".into());
    newer.members[2]
        .more
        .insert("person".into(), serde_json::json!({"id": 7}));
    r.accept(&sign(newer.clone(), 2), NOW).unwrap();
    let next = r.renew(&id(ROOM), &key(2), NOW, &mut dice(1)).unwrap();
    r.accept(&next, NOW).unwrap();
    let list = r.room(&id(ROOM)).unwrap().member_list().unwrap();
    assert_eq!(list.more, newer.more);
    assert_eq!(list.members[2].more, newer.members[2].more);
    assert_eq!(Rooms::restore(&r.save(), &key(1)), Ok(r));
}

#[test]
fn builders_refuse_what_others_would_refuse() {
    let r = rooms(1, members(1, &[1, 2, 3]));
    let room = id(ROOM);
    let name = |by, name: &str, who| {
        let site = Site {
            name: name.into(),
            ..site("x", who)
        };
        r.set_site(&room, &key(by), site, NOW, &mut dice(1))
    };
    assert!(name(2, "minecraft", 3).is_ok());
    assert_eq!(name(3, "minecraft", 3).err(), Some(Refused::NotAllowed));
    assert_eq!(name(2, "Mine craft", 3).err(), Some(Refused::BadName));
    assert_eq!(name(2, "minecraft", 7).err(), Some(Refused::NotAMember));
    let change = |by, change| r.change_rules(&key(by), change, NOW, &mut dice(1)).err();
    let relays = RulesChange {
        relays: Some(vec!["nonsense".into()]),
        ..Default::default()
    };
    assert_eq!(change(ROOM, relays), Some(Refused::BadRelay));
    assert_eq!(change(2, RulesChange::default()), Some(Refused::UnknownRoom));
    let (doc, _) = r
        .invite(&room, &key(2), key(INVITE), "x", u64::MAX, NOW, &mut dice(1))
        .unwrap();
    let expires = match doc.open().unwrap() {
        alan_core::envelope::Document::Invite(i) => i.content().expires,
        _ => unreachable!(),
    };
    assert_eq!(expires, NOW + MAX_VALIDITY);
}
