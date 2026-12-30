mod common;

use alan_core::{dns::Names, documents::Site, rooms::Rooms, sealed::Kind};
use common::*;

const OTHER: u8 = 0x11;

fn query(name: &str, kind: u16) -> Vec<u8> {
    let mut q = vec![0xbe, 0xef, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in name.split('.').filter(|l| !l.is_empty()) {
        q.push(label.len() as u8);
        q.extend(label.as_bytes());
    }
    q.push(0);
    q.extend(kind.to_be_bytes());
    q.extend([0, 1]);
    q
}

/// The code of the answer, and the address in it.
fn ask(names: &Names, name: &str, kind: u16) -> (u8, Option<[u8; 4]>) {
    let q = query(name, kind);
    let a = names.answer(&q).unwrap();
    assert_eq!(a[..2], q[..2]);
    assert_eq!(a[2] & 0x80, 0x80);
    assert_eq!(a[12..q.len()], q[12..]);
    let ip = (a[7] == 1).then(|| a[a.len() - 4..].try_into().unwrap());
    let expected = if ip.is_some() { q.len() + 16 } else { q.len() };
    assert_eq!(a.len(), expected);
    (a[3] & 15, ip)
}

fn state() -> Rooms {
    let mut list = members(1, &[1, 2, 3, 4]);
    list.sites = sites(
        1,
        &[
            site("game", 2),
            site("mine", 1),
            site("gate", 4),
            site("my-game", 3),
        ],
    );
    list.members[3].only = Some(vec![id(2)]);
    rooms(1, list)
}

/// Another room with the same name, and these sites.
fn with_other_room(r: &mut Rooms, all: &[Site]) {
    let secret = alan_core::RoomSecret::new(id(OTHER), [0x60; 32]);
    let (mut room, mut rules, mut list) = (room_doc(1), rules(1), members(1, &[1, 5]));
    (room.room, rules.room, list.room) = (id(OTHER), id(OTHER), id(OTHER));
    rules.about = secret
        .seal(Kind::About, None, 1, &about("treehouse", &[]), &mut dice(1))
        .unwrap();
    list.sites = Some(secret.seal(Kind::Sites, None, 1, &all, &mut dice(1)).unwrap());
    r.add_room(id(OTHER), desk()).unwrap();
    for doc in [sign(room, OTHER), sign(rules, OTHER), sign(list, OTHER)] {
        r.accept(&doc, NOW).unwrap();
    }
    r.know_secret(secret).unwrap();
}

const NXDOMAIN: (u8, Option<[u8; 4]>) = (3, None);

#[test]
fn names_of_members() {
    let mut r = state();
    let names = r.visible_names(NOW);
    assert_eq!(ask(&names, "game.treehouse.alan", 1), (0, Some(ip(2))));
    assert_eq!(ask(&names, "GaMe.TreeHouse.ALAN.", 1), (0, Some(ip(2))));
    assert_eq!(ask(&names, "mine.treehouse.alan", 1), (0, Some(ip(1))));
    for kind in [28, 65, 255, 16, 5] {
        assert_eq!(ask(&names, "my-game.treehouse.alan", kind), (0, None));
        assert_eq!(ask(&names, "nothing.alan", kind), NXDOMAIN);
    }
    assert_eq!(ask(&names, "my-game.treehouse.alan", 1), (0, Some(ip(3))));
    // `gate` talks to device 2 only.
    let hidden = ["gate.treehouse.alan"];
    let missing = [
        "alan",
        "treehouse.alan",
        "game.alan",
        "my-game.alan",
        "x.game.treehouse.alan",
    ];
    for name in hidden.iter().chain(&missing) {
        assert_eq!(ask(&names, name, 1), NXDOMAIN, "{name}");
    }
    for name in ["example.com", "alan.example.com", "", "com", "xalan"] {
        assert_eq!(ask(&names, name, 1), (5, None), "{name}");
    }

    r.switch(&id(ROOM), false).unwrap();
    assert_eq!(r.visible_names(NOW), Names::default());
    r.switch(&id(ROOM), true).unwrap();
    assert_eq!(r.visible_names(NOW + 30 * DAY), Names::default());
}

#[test]
fn a_later_room_of_the_same_name_takes_nothing_away() {
    let mut r = state();
    with_other_room(&mut r, &[site("game", 5), site("new", 5), site("new", 1)]);
    let names = r.visible_names(NOW);
    assert_eq!(ask(&names, "game.treehouse.alan", 1), (0, Some(ip(2))));
    assert_eq!(ask(&names, "new.treehouse.alan", 1), NXDOMAIN);
    assert_eq!(ask(&names, "game.treehouse-2.alan", 1), (0, Some(ip(5))));
    let shown: Vec<_> = r.rooms().map(|room| r.name_of(room)).collect();
    assert_eq!(shown, ["treehouse", "treehouse (2)"]);
    // Nor when the first is switched off.
    r.switch(&id(ROOM), false).unwrap();
    assert_eq!(ask(&r.visible_names(NOW), "game.treehouse.alan", 1), NXDOMAIN);
}

#[test]
fn members_have_an_address_of_their_own_name() {
    let given = |all: &[(u8, &str)], given: &[Site]| {
        let mut list = members(1, &[]);
        list.members = all.iter().map(|(n, name)| member_named(id(*n), name)).collect();
        list.sites = sites(1, given);
        rooms(1, list)
    };
    let shown = |r: &Rooms| -> Vec<(u8, String)> {
        let own = &r.own_names()[&id(ROOM)];
        let name = |n: u8| own.get(&id(n)).map(|name| (n, name.replace(".treehouse", "")));
        (1..=9).filter_map(name).collect()
    };
    let is = |r: &Rooms, wanted: &[(u8, &str)]| {
        let wanted: Vec<_> = wanted.iter().map(|(n, name)| (*n, name.to_string())).collect();
        assert_eq!(shown(r), wanted);
    };

    let r = given(&[(1, "Vlad"), (2, "Ștefan Pop!"), (3, "李")], &[]);
    is(&r, &[(1, "vlad"), (2, "stefan-pop")]);
    let names = r.visible_names(NOW);
    assert_eq!(ask(&names, "stefan-pop.treehouse.alan", 1), (0, Some(ip(2))));
    assert_eq!(ask(&names, "vlad.treehouse.alan", 1), (0, Some(ip(1))));
    assert_eq!(ask(&names, "vlad.alan", 1), NXDOMAIN);

    // The order of the list decides, and whoever comes later changes nothing for the others.
    let four = [(5, "vlad"), (1, "Vlad"), (2, "VLAD"), (3, "Vlad 2")];
    is(
        &given(&four[..3], &[]),
        &[(1, "vlad-2"), (2, "vlad-3"), (5, "vlad")],
    );
    is(
        &given(&four, &[]),
        &[(1, "vlad-2"), (2, "vlad-3"), (3, "vlad-2-2"), (5, "vlad")],
    );

    // What somebody gave on purpose comes first.
    let r = given(&[(1, "Vlad"), (2, "Map")], &[site("map", 1), site("vlad", 1)]);
    is(&r, &[(1, "vlad"), (2, "map-2")]);
    let names = r.visible_names(NOW);
    assert_eq!(ask(&names, "map.treehouse.alan", 1), (0, Some(ip(1))));
    assert_eq!(ask(&names, "map-2.treehouse.alan", 1), (0, Some(ip(2))));

    // One label, however long
    let long = "a".repeat(32);
    let r = given(&[(1, &long), (2, &long)], &[]);
    is(&r, &[(1, &long), (2, &("a".repeat(30) + "-2"))]);
}

#[test]
fn hostile_queries() {
    let names = state().visible_names(NOW);
    let good = query("game.treehouse.alan", 1);
    let code = |q: &[u8]| names.answer(q).map(|a| a[3] & 15);
    for length in 0..12 {
        assert_eq!(names.answer(&good[..length]), None);
    }
    for length in 12..good.len() {
        assert_eq!(code(&good[..length]), Some(1), "{length}");
    }
    let changed = |at: usize, value: u8| {
        let mut q = good.clone();
        q[at] = value;
        q
    };
    assert_eq!(code(&changed(2, 0x81)), None); // an answer
    assert_eq!(code(&changed(2, 0x28)), Some(4)); // an update
    assert_eq!(code(&changed(5, 0)), Some(1));
    assert_eq!(code(&changed(5, 2)), Some(1));
    assert_eq!(code(&changed(12, 0xc0)), Some(1)); // a pointer
    assert_eq!(code(&changed(12, 0x40)), Some(1));
    assert_eq!(code(&changed(good.len() - 1, 3)), Some(5)); // class CHAOS
    // One label with a dot in it is not two.
    let mut joined = query("game-treehouse.alan", 1);
    joined[12 + 5] = b'.';
    assert_eq!(code(&joined), Some(3));
    assert_eq!(code(&query(&"a.".repeat(126), 1)), Some(5));
    assert_eq!(code(&query(&"a.".repeat(128), 1)), Some(1));
    // Extra records, such as EDNS, are ignored.
    let edns = [&good[..], &[0, 0, 41, 4, 208, 0, 0, 0, 0, 0, 0]].concat();
    assert_eq!(names.answer(&edns).unwrap().len(), good.len() + 16);

    let mut x = 1u32;
    for _ in 0..200_000 {
        let mut q = good.clone();
        for _ in 0..4 {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let at = (x >> 16) as usize % q.len();
            q[at] = (x >> 8) as u8;
        }
        assert!(names.answer(&q).is_none_or(|a| a.len() <= 300));
    }
}
