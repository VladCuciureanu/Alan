//! Devices with each other, while the front desk is away.

mod common;

use std::{net::Ipv4Addr, sync::Arc, time::Duration};

use alan_core::{
    Refused,
    dns::NAME_SERVER,
    documents::{Join, Members},
    envelope::{Document, Envelope, Signed},
    filter::Port,
    sealed::Kind,
};
use alan_net::{
    book::From,
    pipe::serve_connection,
    store::RelayHost,
    util::{fill, new_secret, unix_now},
};
use common::{
    Device, NOWHERE, Owner, World, connected, dial, dial_from, frame, free_port, nobody, tcp, twins, udp,
    until,
};
use iroh::endpoint::Connection;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

const ALL: Ipv4Addr = Ipv4Addr::new(10, 213, 255, 255);
const GAME: u16 = 3979;

/// It looks like a sealed one, but nobody can open it.
fn a_name() -> String {
    data_encoding::BASE64.encode(&[0; 28 + 32 + 16])
}

#[tokio::test(flavor = "multi_thread")]
async fn two_rooms_at_once_stay_apart() {
    let world = World::new(NOWHERE);
    let (one, two, three) = (world.known(), world.known(), world.known());
    let first = Owner::new(&one, "first", &[&two]);
    let second = Owner::new(&one, "second", &[&three]);
    first.give(&[&one, &two]);
    second.give(&[&one, &three]);
    for device in [&one, &two, &three] {
        device.on().await;
        assert_eq!(device.state()["me"]["ip"], device.ip().to_string());
    }
    connected(&[&one, &two]).await;
    connected(&[&one, &three]).await;
    assert!(!two.sees(&three));

    // Hosted for the first room only.
    one.host(&first.room, "OpenTTD", &[Port::Udp(GAME)]);
    let ask = |d: &Device| udp((d.ip(), 5000), (one.ip(), GAME), b"hello");
    two.send(&ask(&two)).await;
    one.gets(&ask(&two)).await;
    three.send(&ask(&three)).await;
    one.gets_nothing().await;
    assert_eq!(one.dropped("closed_port"), 1);
    let hosted = || two.state()["rooms"][0]["hosted"][0]["label"] == "OpenTTD";
    until(3, "the others hear of the game", hosted).await;
    assert_eq!(three.state()["rooms"][0]["hosted"], json!([]));

    // Two rooms are on: broadcasts go nowhere until one is chosen.
    two.host(&first.room, "game", &[Port::Udp(GAME)]);
    three.host(&second.room, "game", &[Port::Udp(GAME)]);
    let search = udp((one.ip(), 6000), (ALL, GAME), b"anybody?");
    one.send(&search).await;
    two.gets_nothing().await;
    assert_eq!(one.dropped("no_lan_room"), 1);
    one.ask(json!({"do": "lan_room", "room": first.room}))
        .await
        .unwrap();
    one.send(&search).await;
    two.gets(&search).await;
    three.gets_nothing().await;

    // A room that is switched off permits nobody.
    one.ask(json!({"do": "switch_room", "room": second.room, "on": false}))
        .await
        .unwrap();
    until(1, "the second room is off", || !three.sees(&one)).await;
    assert!(two.sees(&one));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_who_is_removed_is_cut_off_at_once() {
    let world = World::new(NOWHERE);
    let (one, two, three) = (world.known(), world.known(), world.known());
    let mut owner = Owner::new(&one, "room", &[&two, &three]);
    owner.give(&[&one, &two, &three]);
    for device in [&one, &two, &three] {
        device.on().await;
    }
    connected(&[&one, &two, &three]).await;

    // Only one of them hears of it; the others learn it from each other.
    let removal = owner
        .rooms
        .remove(&owner.room, &owner.key, &two.id, unix_now(), &mut fill)
        .unwrap();
    removal.iter().for_each(|d| owner.take(d));
    one.accept(&removal);
    until(1, "the removed member is cut off", || {
        !two.sees(&one) && !two.sees(&three)
    })
    .await;
    assert!(one.sees(&three));
    assert!(!three.book().permits(&two.id));

    // Coming back with its old list changes nothing.
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(!two.sees(&one) && !two.sees(&three));
    assert!(one.dropped("refused_connection") > 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_member_brings_its_own_join() {
    let world = World::new(NOWHERE);
    let (one, two) = (world.known(), world.known());
    let mut owner = Owner::new(&one, "room", &[]);
    owner.give(&[&one]);
    owner.join(&two, "new");
    owner.give(&[&two]);
    one.on().await;
    two.on().await;
    connected(&[&one, &two]).await;
    let shown = || one.state()["rooms"][0]["members"][1]["name"] == "new";
    until(1, "the new member is shown", shown).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn names_are_answered_inside_the_adapter() {
    let world = World::new(NOWHERE);
    let (one, two) = (world.known(), world.known());
    let mut owner = Owner::new(&one, "room", &[&two]);
    owner.names(&two, "game");
    owner.give(&[&one, &two]);
    one.on().await;
    let query = b"\x12\x34\x01\0\0\x01\0\0\0\0\0\0\x04game\x04room\x04alan\0\0\x01\0\x01";
    one.send(&udp((one.ip(), 5353), (NAME_SERVER, 53), query)).await;
    let answer = one.next(Duration::from_secs(2)).await.unwrap();
    assert_eq!(answer[12..16], NAME_SERVER.octets());
    assert!(answer.ends_with(&two.ip().octets()));
    let names = &one.state()["rooms"][0]["sites"];
    assert_eq!(names[0]["full"], "game.room.alan");
}

/// What the name server of `one` says about `<name>.<room>.alan`.
async fn looked_up(one: &Device, name: &str, room: &str) -> Ipv4Addr {
    let label = |text: &str| [&[text.len() as u8], text.as_bytes()].concat();
    let start = b"\x12\x34\x01\0\0\x01\0\0\0\0\0\0".to_vec();
    let query = [
        start,
        label(name),
        label(room),
        label("alan"),
        b"\0\0\x01\0\x01".to_vec(),
    ]
    .concat();
    one.send(&udp((one.ip(), 5353), (NAME_SERVER, 53), &query)).await;
    let answer = one.next(Duration::from_secs(2)).await.unwrap();
    <[u8; 4]>::try_from(&answer[answer.len() - 4..]).unwrap().into()
}

/// UDP and TCP from `a` to `b` and back, under the addresses that each has for the other, with good checksums.
async fn talk(a: &Device, b: &Device) {
    let (at_a, at_b) = (a.address_of(b), b.address_of(a));
    let (from, to) = (5000, GAME);
    let datagram = |payload: &'static [u8]| move |from, to| udp(from, to, payload);
    let segment = |flags, payload: &'static [u8]| move |from, to| tcp(from, to, flags, payload);
    type Make = Box<dyn Fn((Ipv4Addr, u16), (Ipv4Addr, u16)) -> Vec<u8>>;
    let there_and_back: [[Make; 2]; 3] = [
        [Box::new(datagram(b"hello")), Box::new(datagram(b"welcome"))],
        [Box::new(segment("s", b"")), Box::new(segment("sa", b""))],
        [Box::new(segment("a", b"ask")), Box::new(segment("a", b"answer"))],
    ];
    for [there, back] in there_and_back {
        a.send(&there((a.ip(), from), (at_a, to))).await;
        b.gets(&there((at_b, from), (b.ip(), to))).await;
        b.send(&back((b.ip(), to), (at_b, from))).await;
        a.gets(&back((at_a, to), (a.ip(), from))).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_friends_with_one_address_in_two_rooms() {
    let world = World::new(NOWHERE);
    let one = world.known();
    let [two, three] = twins().map(|key| world.known_as(key));
    assert_eq!(two.ip(), three.ip());
    let open = [Port::Udp(GAME), Port::Tcp(GAME)];
    for (name, friend) in [("first", &two), ("second", &three)] {
        let mut owner = Owner::new(&one, name, &[friend]);
        owner.names(friend, "game");
        owner.give(&[&one, friend]);
        friend.host(&owner.room, "game", &open);
    }
    for device in [&one, &two, &three] {
        device.on().await;
    }
    connected(&[&one, &two]).await;
    connected(&[&one, &three]).await;

    // The one known first has its own address here, and the other one another.
    assert_eq!(one.address_of(&two), two.ip());
    let elsewhere = one.address_of(&three);
    assert_eq!(elsewhere, alan_core::addresses::address(&three.id, 1));
    talk(&one, &two).await;
    talk(&one, &three).await;
    assert_eq!(looked_up(&one, "game", "first").await, two.ip());
    assert_eq!(looked_up(&one, "game", "second").await, elsewhere);

    // An answer of the other one does not count, and neither does the address that it has here only.
    one.send(&udp((one.ip(), 7000), (two.ip(), GAME), b"to two"))
        .await;
    two.gets(&udp((two.address_of(&one), 7000), (two.ip(), GAME), b"to two"))
        .await;
    let wrong = udp((three.ip(), GAME), (three.address_of(&one), 7000), b"me");
    three.send(&wrong).await;
    one.gets_nothing().await;
    assert_eq!(one.dropped("closed_port"), 1);

    // The same after a restart, although the first friend is gone.
    let first = one.book().room_ids()[0];
    one.ask(json!({"do": "leave", "room": first})).await.unwrap();
    let key = one.book().device().clone();
    one.daemon.stop().await;
    let copy = tempfile::tempdir().unwrap();
    for file in ["rooms.json", "settings.json"] {
        std::fs::copy(one.folder.path().join(file), copy.path().join(file)).unwrap();
    }
    drop(one);
    let one = world.device_in(copy, key);
    one.on().await;
    connected(&[&one, &three]).await;
    assert_eq!(one.address_of(&three), elsewhere);
    talk(&one, &three).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_friend_with_the_address_of_this_device() {
    let world = World::new(NOWHERE);
    let [one, two] = twins().map(|key| world.known_as(key));
    let owner = Owner::new(&one, "room", &[&two]);
    owner.give(&[&one, &two]);
    for device in [&one, &two] {
        device.host(&owner.room, "game", &[Port::Udp(GAME), Port::Tcp(GAME)]);
        device.on().await;
    }
    connected(&[&one, &two]).await;
    assert_eq!(one.ip(), two.ip());
    // Each keeps its own, and has the other one elsewhere.
    for (a, b) in [(&one, &two), (&two, &one)] {
        assert_ne!(a.address_of(b), a.ip());
        assert_eq!(a.address_of(a), a.ip());
        talk(a, b).await;
    }
    // A broadcast comes from there as well.
    one.send(&udp((one.ip(), 6000), (ALL, GAME), b"anybody?")).await;
    two.gets(&udp((two.address_of(&one), 6000), (ALL, GAME), b"anybody?"))
        .await;
}

async fn closed(connection: &Connection, seconds: u64, code: &str) {
    let reason = tokio::time::timeout(Duration::from_secs(seconds), connection.closed()).await;
    let reason = reason.expect("still connected").to_string();
    assert!(reason.contains(code), "{reason}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_learns_and_reaches_nothing() {
    let world = World::new(NOWHERE);
    let (one, two) = (world.known(), world.known());
    let owner = Owner::new(&one, "room", &[&two]);
    owner.give(&[&one, &two]);
    one.host(&owner.room, "game", &[Port::Udp(GAME)]);
    one.on().await;

    let (_endpoint, stranger) = dial(&world, &new_secret(), &one).await;
    let mut write = stranger.open_uni().await.unwrap();
    write
        .write_all(&frame(&json!({"hello": {"format": 3, "rooms": [owner.room]}})))
        .await
        .unwrap();
    // Also the room's own documents do not help.
    for document in owner.documents() {
        write.write_all(&frame(&json!({"doc": document}))).await.unwrap();
    }
    let forged = udp((two.ip(), 5000), (one.ip(), GAME), b"hello");
    stranger.send_datagram(forged.into()).unwrap();
    let mut read = stranger.accept_uni().await.unwrap();
    let mut heard = Vec::new();
    let mut part = [0; 1000];
    while let Ok(Some(n)) = read.read(&mut part).await {
        heard.extend_from_slice(&part[..n]);
    }
    assert_eq!(heard, frame(&json!({"hello": {"format": 3, "rooms": []}})));
    closed(&stranger, 1, "403").await;
    one.gets_nothing().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crowd_from_one_address_is_refused_at_the_door() {
    let world = World::new(NOWHERE);
    let one = world.known();
    let owner = Owner::new(&one, "room", &[]);
    owner.give(&[&one]);
    one.on().await;
    let (world, one) = (std::sync::Arc::new(world), std::sync::Arc::new(one));
    let mut attempts = tokio::task::JoinSet::new();
    for _ in 0..80 {
        let (world, one) = (world.clone(), one.clone());
        attempts.spawn(async move {
            tokio::time::timeout(Duration::from_secs(2), dial(&world, &new_secret(), &one))
                .await
                .ok()
        });
    }
    let let_in: Vec<_> = attempts.join_all().await.into_iter().flatten().collect();
    assert!((1..=33).contains(&let_in.len()), "{} of 80", let_in.len());
    for (_, connection) in &let_in {
        closed(connection, 8, "403").await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_who_breaks_the_rules_is_disconnected() {
    let world = World::new(NOWHERE);
    let one = world.known();
    let evil = world.known();
    let key = evil.book().device().clone();
    let owner = Owner::new(&one, "room", &[&evil]);
    owner.give(&[&one]);
    one.host(&owner.room, "game", &[Port::Udp(GAME)]);
    one.on().await;

    let hello = frame(&json!({"hello": {"format": 3, "rooms": [owner.room]}}));
    let too_long = [hello.clone(), 10_000_000u32.to_be_bytes().to_vec()].concat();
    let bad_label =
        json!({"hosted": [{"id": "11".repeat(16), "room": owner.room, "label": "a\u{202e}b", "ports": []}]});
    for bytes in [
        frame(&json!({"doc": {}})),
        frame(&json!([1])),
        frame(&json!({"hosted": []})), // before the hello
        too_long,
        [hello.clone(), frame(&bad_label)].concat(),
    ] {
        let (_endpoint, connection) = dial(&world, &key, &one).await;
        let mut write = connection.open_uni().await.unwrap();
        write.write_all(&bytes).await.unwrap();
        closed(&connection, 3, "400").await;
    }

    // Packets count only after a hello that names a common room.
    let (_endpoint, connection) = dial(&world, &key, &one).await;
    let packet = udp((evil.ip(), 5000), (one.ip(), GAME), b"hello");
    connection.send_datagram(packet.clone().into()).unwrap();
    one.gets_nothing().await;
    let mut write = connection.open_uni().await.unwrap();
    write.write_all(&hello).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    connection.send_datagram(packet.clone().into()).unwrap();
    one.gets(&packet).await;
    // With somebody else's address they never do.
    let forged = udp((one.ip(), 5000), (one.ip(), GAME), b"hello");
    connection.send_datagram(forged.into()).unwrap();
    one.gets_nothing().await;
    assert_eq!(one.dropped("wrong_source"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_network_ends_with_the_window() {
    let world = World::new(NOWHERE);
    let one = world.known();
    let owner = Owner::new(&one, "room", &[]);
    owner.give(&[&one]);

    let open = || {
        let (ours, theirs) = tokio::io::duplex(1 << 20);
        tokio::spawn(serve_connection(one.daemon.clone(), theirs, false));
        let (read, write) = tokio::io::split(ours);
        (BufReader::new(read).lines(), write)
    };
    let (mut lines, mut write) = open();
    let (_other_lines, mut other) = open();
    write
        .write_all(b"{\"id\":7,\"do\":\"hello\",\"protocol\":2}\n")
        .await
        .unwrap();
    let hello: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
    assert_eq!(
        (&hello["id"], &hello["ok"], &hello["admin"]),
        (&json!(7), &json!(true), &json!(false))
    );
    assert_eq!(hello["state"]["power"], "off");
    assert_eq!(hello["state"]["rooms"][0]["role"], "member"); // its key was never stored here

    write
        .write_all(b"{\"id\":8,\"do\":\"remove_member\",\"room\":\"x\"}\n{\"id\":9,\"do\":\"on\"}\n")
        .await
        .unwrap();
    let mut seen = Vec::new();
    while !seen.iter().any(|m: &Value| m["power"] == "on") {
        let line = lines.next_line().await.unwrap().unwrap();
        seen.push(serde_json::from_str::<Value>(&line).unwrap());
    }
    let answer = |id: u64| seen.iter().find(|m| m["id"] == id).unwrap();
    assert_eq!(answer(8)["error"], "bad_request");
    assert_eq!(answer(9)["ok"], true);

    // Another window that closes changes nothing; the one that switched on takes the network with it.
    other.shutdown().await.unwrap();
    drop((_other_lines, other));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(*one.daemon.power().borrow(), "on");
    drop((lines, write));
    until(4, "switched off", || *one.daemon.power().borrow() == "off").await;

    // A line without an end is not collected for ever.
    let (ours, theirs) = tokio::io::duplex(1 << 20);
    let served = tokio::spawn(serve_connection(one.daemon.clone(), theirs, false));
    let (mut read, mut write) = tokio::io::split(ours);
    let _ = write.write_all(&[b' '; 70_000]).await;
    served.await.unwrap();
    assert_eq!(read.read(&mut [0; 10]).await.unwrap(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_firewall_follows_what_is_hosted() {
    let world = World::new(NOWHERE);
    let one = world.known();
    let owner = Owner::new(&one, "room", &[]);
    owner.give(&[&one]);
    let rules = || one.firewall.0.lock().unwrap().clone();
    let ports = |ports: &[Port]| Some((ports.iter().copied().collect(), None));
    assert_eq!(rules(), None);
    one.on().await;
    assert_eq!(rules(), ports(&[]));
    one.host(&owner.room, "game", &[Port::Udp(GAME), Port::Tcp(GAME)]);
    until(2, "opened", || {
        rules() == ports(&[Port::Udp(GAME), Port::Tcp(GAME)])
    })
    .await;
    one.ask(json!({"do": "unhost", "game": one.book().hosting()[0].id}))
        .await
        .unwrap();
    until(2, "closed", || rules() == ports(&[])).await;
    one.host(&owner.room, "game", &[Port::Udp(GAME)]);
    one.ask(json!({"do": "off"})).await.unwrap();
    until(5, "taken out", || {
        rules().is_none() && one.state()["power"] == "off"
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_firewall_is_open_for_a_relay_only_while_it_runs() {
    let world = World::new(NOWHERE);
    let one = world.known();
    let port = free_port();
    let host = |on| {
        let url = format!("http://127.0.0.1:{port}");
        let wish = RelayHost { on, url };
        one.book().change_settings(|s| s.relay_host = Some(wish)).unwrap();
    };
    let open = || one.firewall.0.lock().unwrap().clone().map(|(_, relay)| relay);
    host(true);
    one.on().await;
    until(3, "opened", || open() == Some(Some(port))).await;
    host(false);
    until(3, "closed", || open() == Some(None)).await;

    // Not for a relay that cannot start.
    let other = std::net::TcpListener::bind(("0.0.0.0", port)).unwrap();
    host(true);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(open(), Some(None));
    drop(other);
    until(8, "opened later", || open() == Some(Some(port))).await;

    one.ask(json!({"do": "off"})).await.unwrap();
    until(5, "taken out", || open().is_none()).await;
    let port_is_free = || std::net::TcpListener::bind(("0.0.0.0", port)).is_ok();
    until(2, "and its port is free", port_is_free).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fixed_port_is_free_after_off_and_missing_it_is_said() {
    let world = World::new(NOWHERE);
    let port = free_port();
    let one = world.device_with(tempfile::tempdir().unwrap(), new_secret(), port);
    one.book().registered(&nobody()).unwrap();
    let two = world.known();
    let owner = Owner::new(&one, "room", &[&two]);
    owner.give(&[&one, &two]);
    two.on().await;
    let bind = || std::net::UdpSocket::bind(("0.0.0.0", port));
    for _ in 0..3 {
        one.on().await;
        connected(&[&one, &two]).await;
        assert!(bind().is_err());
        one.ask(json!({"do": "off"})).await.unwrap();
        until(5, "off", || one.state()["power"] == "off").await;
        // iroh lets go of it a moment later.
        until(2, "its port is free", || bind().is_ok()).await;
        until(2, "two knows it", || !two.sees(&one)).await;
    }

    let other = bind().unwrap();
    one.ask(json!({"do": "on"})).await.unwrap();
    until(15, "given up", || {
        one.state()["problem"]["code"] == "port_in_use" && one.state()["power"] == "off"
    })
    .await;
    // The button works: it waits for the port, and can be switched off meanwhile.
    one.ask(json!({"do": "on"})).await.unwrap();
    until(2, "waits", || one.state()["power"] == "starting").await;
    one.ask(json!({"do": "off"})).await.unwrap();
    until(2, "off at once", || one.state()["power"] == "off").await;
    one.ask(json!({"do": "on"})).await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    drop(other);
    until(5, "on", || one.state()["power"] == "on").await;
    assert_ne!(one.state()["problem"]["code"], "port_in_use");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_keeps_rooms_and_versions() {
    let world = World::new(NOWHERE);
    let (one, two) = (world.known(), world.known());
    let owner = Owner::new(&one, "room", &[&two]);
    owner.give(&[&one]);
    let old: Vec<Envelope> = owner.documents();
    let new = owner
        .rooms
        .renew(&owner.room, &owner.key, unix_now(), &mut fill)
        .unwrap();
    one.accept(&[new]);
    let key = one.book().device().clone();
    let Device { daemon, folder, .. } = one;
    let copy = tempfile::tempdir().unwrap();
    for file in ["rooms.json", "settings.json", "device.key"] {
        std::fs::copy(folder.path().join(file), copy.path().join(file)).unwrap();
    }
    drop((daemon, folder));

    let again = world.device_in(copy, key);
    let refused = old
        .iter()
        .filter(|d| d.kind == "members")
        .map(|d| again.book().accept(d, From::Member));
    assert!(refused.into_iter().all(|r| r == Err(alan_core::Refused::Older)));
    again.on().await;
    assert_eq!(again.state()["rooms"][0]["name"], "room");
    let down = || again.state()["problem"]["code"] == "desk_down";
    until(5, "the missing service is shown", down).await;
}

/// Strangers who take nothing from us hold their places no longer than others, and a friend gets in between them.
#[tokio::test(flavor = "multi_thread")]
async fn a_friend_gets_in_while_strangers_try() {
    let world = std::sync::Arc::new(World::new(NOWHERE));
    let one = std::sync::Arc::new(world.known());
    let mut owner = Owner::new(&one, "room", &[]);
    owner.give(&[&one]);
    one.on().await;

    let mut first = Vec::new();
    for _ in 0..6 {
        first.push(dial_from(&world, &new_secret(), &one, "127.0.0.1:0", 0).await);
    }
    for (_, connection) in &first {
        closed(connection, 7, "403").await;
    }

    // Now without end, from as many addresses as it takes to fill every place.
    let mut strangers = tokio::task::JoinSet::new();
    for n in 0..40 {
        let (world, one) = (world.clone(), one.clone());
        strangers.spawn(async move {
            loop {
                let from = format!("127.0.1.{}:0", 1 + n % 10);
                let visit = async {
                    let (_endpoint, c) = dial_from(&world, &new_secret(), &one, &from, 0).await;
                    c.closed().await;
                };
                let _ = tokio::time::timeout(Duration::from_secs(8), visit).await;
            }
        });
    }
    tokio::time::sleep(Duration::from_secs(4)).await;
    let friend = world.known();
    owner.join(&friend, "friend");
    owner.give(&[&friend]);
    friend.on().await;
    until(20, "the friend is in", || one.sees(&friend)).await;
}

/// What strangers show never makes this device ask the front desk, and what members show does so rarely.
#[tokio::test(flavor = "multi_thread")]
async fn documents_that_do_not_fit_cause_few_requests() {
    let world = World::new(NOWHERE);
    let one = world.known();
    let owner = Owner::new(&one, "room", &[]);
    owner.give(&[&one]);
    let bogus = || {
        let (invite, device) = (new_secret(), new_secret());
        let join = Join::new(owner.room, invite.id(), &device, a_name());
        Signed::new(join, &invite).unwrap().into_envelope()
    };
    let book = one.book();
    let asks = async || {
        let wait = Duration::from_millis(200);
        tokio::time::timeout(wait, book.wanted(&nobody().id, || true))
            .await
            .is_ok()
    };
    assert_eq!(book.accept(&bogus(), From::Visitor), Err(Refused::MissingInvite));
    book.take(&bogus(), Some(&owner.room), From::Visitor);
    assert!(!asks().await);
    book.take(&bogus(), Some(&owner.room), From::Member);
    // Not while the user's own requests need what is left.
    let wait = Duration::from_millis(200);
    assert!(
        tokio::time::timeout(wait, book.wanted(&nobody().id, || false))
            .await
            .is_err()
    );
    assert!(asks().await);
    for _ in 0..50 {
        book.take(&bogus(), Some(&owner.room), From::Member);
        assert!(!asks().await, "again within a minute");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_admins_list_that_skips_versions_waits_for_the_service() {
    let world = World::new(NOWHERE);
    let (one, two, three) = (world.known(), world.known(), world.known());
    let mut owner = Owner::new(&one, "room", &[&two, &three]);
    let change = alan_core::RulesChange {
        admins: Some(vec![two.id]),
        ..Default::default()
    };
    let docs = owner
        .rooms
        .change_rules(&owner.key, change, unix_now(), &mut fill)
        .unwrap();
    docs.iter().for_each(|d| owner.take(d));
    owner.give(&[&one]);

    let known = owner.rooms.room(&owner.room).unwrap().member_list().unwrap();
    let by_two = |version: u64| {
        let mut list: Members = known.clone();
        list.version = version;
        list.members.retain(|m| m.id != three.id);
        Signed::new(list, two.book().device()).unwrap().into_envelope()
    };
    let list = by_two(unix_now());
    one.book().take(&list, Some(&owner.room), From::Visitor);
    assert!(one.book().permits(&three.id), "held, not applied");
    one.book().take(&list, Some(&owner.room), From::Member);
    let desk = nobody().id;
    let asked = tokio::time::timeout(Duration::from_secs(1), one.book().wanted(&desk, || true));
    assert_eq!(asked.await.unwrap(), [owner.room].into());
    let confirmed = by_two(known.version + 3);
    one.book()
        .take(&confirmed, Some(&owner.room), From::Desk(nobody().id));
    assert!(!one.book().permits(&three.id));
    assert!(matches!(confirmed.open(), Ok(Document::Members(_))));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_front_desk_says_is_bounded() {
    let world = World::new(NOWHERE);
    let one = world.known();
    let (two, three) = (world.known(), world.known());
    let owner = Owner::new(&one, "room", &[&two, &three]);
    owner.give(&[&one]);
    let (desk, other) = (nobody().id, new_secret().id());
    let book = one.book();

    let ids: Vec<_> = (0..2000).map(|_| new_secret().id()).collect();
    for id in &ids {
        book.set_online(&desk, *id, [(two.id, None)]);
        book.set_closed(&desk, *id, true);
    }
    assert_eq!(book.is_online(&two.id), None);
    assert!(ids.iter().all(|id| !book.is_closed(id)));

    // Another front desk has nothing to say about this room.
    book.set_online(&other, owner.room, [(two.id, None)]);
    book.set_closed(&other, owner.room, true);
    assert_eq!(book.is_online(&two.id), None);
    assert!(!book.is_closed(&owner.room));
    let newer = owner
        .rooms
        .renew(&owner.room, &owner.key, unix_now(), &mut fill)
        .unwrap();
    assert_eq!(book.accept(&newer, From::Desk(other)), Err(Refused::OtherDesk));

    book.set_online(&desk, owner.room, [(two.id, None)]);
    assert_eq!(
        (book.is_online(&two.id), book.is_online(&three.id)),
        (Some(true), Some(false))
    );
    book.set_closed(&desk, owner.room, true);
    one.ask(json!({"do": "leave", "room": owner.room})).await.unwrap();
    assert!(!book.is_closed(&owner.room));
}

/// Whatever a member or a front desk names, this device connects only to relays that it would use anyway.
#[tokio::test(flavor = "multi_thread")]
async fn nobody_chooses_the_relays_of_others() {
    let world = World::new(NOWHERE);
    let (one, two) = (world.known(), world.known());
    let mut owner = Owner::new(&one, "room", &[&two]);
    let own = "http://own.example:3340";
    let change = alan_core::RulesChange {
        relays: Some(vec![own.into()]),
        ..Default::default()
    };
    let docs = owner
        .rooms
        .change_rules(&owner.key, change, unix_now(), &mut fill)
        .unwrap();
    docs.iter().for_each(|d| owner.take(d));
    owner.give(&[&one]);
    let (book, desk) = (one.book(), nobody().id);
    let relays = || {
        book.relays_to(&two.id)
            .iter()
            .map(|r| r.host_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let room = owner.rooms.room(&owner.room).unwrap();
    let says = |about: &alan_core::Id, url: &str| {
        let secret = room.current_secret().unwrap();
        let sealed = secret
            .seal(Kind::Relay, Some(about), unix_now(), &url, &mut fill)
            .unwrap();
        book.set_online(&desk, owner.room, [(two.id, Some(sealed))]);
    };
    book.set_desk_relay(desk, Some("https://desk.example".parse().unwrap()));
    assert_eq!(relays(), ["own.example", "desk.example"]);
    says(&two.id, own);
    assert_eq!(relays(), ["own.example"]);
    says(&two.id, "https://desk.example");
    assert_eq!(relays(), ["desk.example"]);
    let public = iroh::RelayMode::Default.relay_map().urls::<Vec<_>>()[0].clone();
    says(&two.id, public.as_str());
    assert_eq!(relays(), [public.host_str().unwrap()]);
    // One of their choice, and what somebody else said.
    says(&two.id, "http://192.168.1.1:80");
    assert_eq!(relays(), ["own.example", "desk.example"]);
    says(&one.id, own);
    assert_eq!(relays(), ["own.example", "desk.example"]);
    book.set_online(&desk, owner.room, [(two.id, Some("nonsense".into()))]);
    assert_eq!(relays(), ["own.example", "desk.example"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn later_additions_do_not_disconnect() {
    let world = World::new(NOWHERE);
    let (one, evil) = (world.known(), world.known());
    let owner = Owner::new(&one, "room", &[&evil]);
    owner.give(&[&one]);
    one.on().await;
    let key = evil.book().device().clone();
    let good = json!({"id": "11".repeat(16), "room": owner.room, "label": "game", "ports": [{"proto": "udp", "port": GAME}], "new": 1});
    let (_endpoint, connection) = dial(&world, &key, &one).await;
    let mut write = connection.open_uni().await.unwrap();
    for part in [
        json!({"hello": {"format": 3, "rooms": [owner.room], "new": 1}}),
        json!({"voice": {"room": owner.room}}),
        json!({"hosted": [good, {"room": owner.room, "ports": [{"proto": "sctp", "port": 1}]}]}),
    ] {
        write.write_all(&frame(&part)).await.unwrap();
    }
    until(3, "the game is shown", || {
        one.state()["rooms"][0]["hosted"][0]["label"] == "game"
    })
    .await;
    assert!(connection.close_reason().is_none());
    assert_eq!(one.state()["rooms"][0]["hosted"].as_array().unwrap().len(), 1);

    // A member with a newer format is not understood, and the user hears why.
    write
        .write_all(&frame(&json!({"hello": {"format": 4, "rooms": []}})))
        .await
        .unwrap();
    closed(&connection, 3, "426").await;
    until(2, "an update is asked for", || {
        one.state()["problem"]["code"] == "update_needed"
    })
    .await;
}

/// Any program of the owner's account can open the pipe.
#[tokio::test(flavor = "multi_thread")]
async fn an_owner_key_signs_only_for_admins() {
    let world = World::new(NOWHERE);
    let one = world.known();
    let desk = nobody().id;
    one.owns_desk(&nobody(), &new_secret());
    let device = new_secret().id();
    let requests = [
        (
            json!({"do": "admin_creators", "desk": desk, "device": device, "allowed": true}),
            true,
        ),
        (
            json!({"do": "admin_ban", "desk": desk, "device": device, "banned": true}),
            true,
        ),
        (
            json!({"do": "desk_rules", "desk": desk, "invites_let_in": false}),
            true,
        ),
        (json!({"do": "admin_overview", "desk": desk}), false),
        (
            json!({"do": "make_pass", "desk": desk, "name": "n", "uses": 1, "days": 1, "create": false, "note": ""}),
            false,
        ),
    ];
    for (mut request, signs) in requests {
        for admin in [false, true] {
            let (ours, theirs) = tokio::io::duplex(1 << 20);
            tokio::spawn(serve_connection(one.daemon.clone(), theirs, admin));
            let (read, mut write) = tokio::io::split(ours);
            request["id"] = 1.into();
            write.write_all(format!("{request}\n").as_bytes()).await.unwrap();
            let line = BufReader::new(read).lines().next_line().await.unwrap().unwrap();
            let answer: Value = serde_json::from_str(&line).unwrap();
            // Without the front desk, nobody gets further than to it.
            let expected = match signs && !admin {
                true => "needs_admin",
                false => "desk_down",
            };
            assert_eq!(answer["error"], expected, "{request} {admin}");
        }
    }
}

/// What a browser does: one PC's authority, a name, and the other device's site. `None` if it refuses.
async fn browse(player: &Device, server: &Device, name: &str) -> Option<String> {
    let mut roots = rustls::RootCertStore::empty();
    let root = std::fs::read_to_string(player.folder.path().join("authority.crt")).unwrap();
    roots
        .add(alan_pki::Cert::from_pem(&root).unwrap().0.into())
        .unwrap();
    let provider = iroh_relay::tls::default_provider();
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let (here, there) = tokio::io::duplex(64 * 1024);
    let of_site = server
        .site
        .config(server.book(), server.address_of(player))
        .await
        .expect("a certificate");
    let serving = async {
        let mut stream = tokio_rustls::TlsAcceptor::from(of_site)
            .accept(there)
            .await
            .ok()?;
        stream.write_all(b"welcome").await.ok()?;
        stream.shutdown().await.ok()
    };
    let asking = async {
        let name = name.to_string().try_into().unwrap();
        let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
        let mut stream = connector.connect(name, here).await.ok()?;
        let mut text = String::new();
        stream.read_to_string(&mut text).await.ok()?;
        Some(text)
    };
    tokio::join!(serving, asking).1
}

#[tokio::test(flavor = "multi_thread")]
async fn every_player_certifies_the_sites_of_the_others() {
    let world = World::new(NOWHERE);
    let (server, one, two) = (world.known(), world.known(), world.known());
    let mut room = Owner::new(&server, "treehouse", &[&one, &two]);
    room.give(&[&server, &one, &two]);
    for device in [&server, &one, &two] {
        device.on().await;
    }
    connected(&[&server, &one, &two]).await;
    for player in [&one, &two] {
        let names = player.book().names_of(&server.id);
        assert!(!names.is_empty());
        for name in &names {
            assert_eq!(browse(player, &server, name).await.as_deref(), Some("welcome"));
        }
        assert_eq!(browse(player, &server, "other.treehouse.alan").await, None);
        // The name of the other player leads elsewhere.
        let others = player
            .book()
            .names_of(if player.id == one.id { &two.id } else { &one.id });
        assert_eq!(browse(player, &server, &others[0]).await, None);
    }
    // One's certificate is nothing to the other.
    let config = server.site.config(server.book(), Ipv4Addr::new(10, 213, 9, 9));
    assert!(config.await.is_none());

    // A new name is in the certificate a moment later.
    room.names(&server, "shop");
    room.give(&[&server, &one]);
    let site = "shop.treehouse.alan".to_string();
    let has = || one.book().names_of(&server.id).contains(&site);
    until(5, "the new name", has).await;
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while browse(&one, &server, &site).await.is_none() {
        assert!(std::time::Instant::now() < end, "no certificate for the new name");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
