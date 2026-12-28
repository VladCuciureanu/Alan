//! Devices with each other, while the control service is away.

mod common;

use std::{net::Ipv4Addr, time::Duration};

use alan_core::{dns::NAME_SERVER, envelope::Envelope, filter::Port};
use alan_net::{
    node::ALPN,
    pipe::serve_connection,
    util::{endpoint_id, endpoint_key, new_secret, unix_now},
};
use common::{Device, NOWHERE, Owner, World, connected, udp, until};
use iroh::{Endpoint, EndpointAddr, endpoint::Connection, endpoint::presets};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

const ALL: Ipv4Addr = Ipv4Addr::new(10, 213, 255, 255);
const GAME: u16 = 3979;

#[tokio::test(flavor = "multi_thread")]
async fn two_rooms_at_once_stay_apart() {
    let world = World::new(NOWHERE);
    let (one, two, three) = (world.known(1), world.known(2), world.known(3));
    let first = Owner::new(&one, &world.alan, "first", &[&two]);
    let second = Owner::new(&one, &world.alan, "second", &[&three]);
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
    let (one, two, three) = (world.known(1), world.known(2), world.known(3));
    let mut owner = Owner::new(&one, &world.alan, "room", &[&two, &three]);
    owner.give(&[&one, &two, &three]);
    for device in [&one, &two, &three] {
        device.on().await;
    }
    connected(&[&one, &two, &three]).await;

    // Only one of them hears of it; the others learn it from each other.
    let removal = owner
        .rooms
        .remove(&owner.room, &owner.key, &two.id, unix_now())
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
    let (one, two) = (world.known(1), world.known(2));
    let mut owner = Owner::new(&one, &world.alan, "room", &[]);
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
    let (one, two) = (world.known(1), world.known(2));
    let mut owner = Owner::new(&one, &world.alan, "room", &[&two]);
    let named = owner
        .rooms
        .set_name_entry(&owner.room, &owner.key, "game", Some(two.id), unix_now());
    owner.take(&named.unwrap());
    owner.give(&[&one, &two]);
    one.on().await;
    let query = b"\x12\x34\x01\0\0\x01\0\0\0\0\0\0\x04game\x04room\x04alan\0\0\x01\0\x01";
    one.send(&udp((one.ip(), 5353), (NAME_SERVER, 53), query)).await;
    let answer = one.next(Duration::from_secs(2)).await.unwrap();
    assert_eq!(answer[12..16], NAME_SERVER.octets());
    assert!(answer.ends_with(&two.ip().octets()));
    let names = &one.state()["rooms"][0]["names"];
    assert_eq!(names[0]["full"], "game.room.alan");
}

/// A program that is no Alan, with a key of its choice.
async fn dial(world: &World, key: &alan_core::Secret, to: &Device) -> (Endpoint, Connection) {
    let endpoint = Endpoint::builder(presets::Minimal)
        .relay_mode(iroh::RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr("127.0.0.1:0")
        .unwrap()
        .address_lookup(world.lookup.clone())
        .secret_key(endpoint_key(key))
        .bind()
        .await
        .unwrap();
    let address = EndpointAddr::new(endpoint_id(&to.id).unwrap()).with_ip_addr(to.address);
    let connection = endpoint.connect(address, ALPN).await.unwrap();
    (endpoint, connection)
}

fn frame(json: &Value) -> Vec<u8> {
    let json = json.to_string();
    [&(json.len() as u32).to_be_bytes()[..], json.as_bytes()].concat()
}

async fn closed(connection: &Connection, seconds: u64, code: &str) {
    let reason = tokio::time::timeout(Duration::from_secs(seconds), connection.closed()).await;
    let reason = reason.expect("still connected").to_string();
    assert!(reason.contains(code), "{reason}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_learns_and_reaches_nothing() {
    let world = World::new(NOWHERE);
    let (one, two) = (world.known(1), world.known(2));
    let owner = Owner::new(&one, &world.alan, "room", &[&two]);
    owner.give(&[&one, &two]);
    one.host(&owner.room, "game", &[Port::Udp(GAME)]);
    one.on().await;

    let (_endpoint, stranger) = dial(&world, &new_secret(), &one).await;
    let mut write = stranger.open_uni().await.unwrap();
    write
        .write_all(&frame(&json!({"hello": {"protocol": 1, "rooms": [owner.room]}})))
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
    assert_eq!(heard, frame(&json!({"hello": {"protocol": 1, "rooms": []}})));
    closed(&stranger, 1, "403").await;
    one.gets_nothing().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crowd_from_one_address_is_refused_at_the_door() {
    let world = World::new(NOWHERE);
    let one = world.known(1);
    let owner = Owner::new(&one, &world.alan, "room", &[]);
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
    let one = world.known(1);
    let evil = world.known(2);
    let key = evil.book().device().clone();
    let owner = Owner::new(&one, &world.alan, "room", &[&evil]);
    owner.give(&[&one]);
    one.host(&owner.room, "game", &[Port::Udp(GAME)]);
    one.on().await;

    let hello = frame(&json!({"hello": {"protocol": 1, "rooms": [owner.room]}}));
    let too_long = [hello.clone(), 10_000_000u32.to_be_bytes().to_vec()].concat();
    let bad_label = json!({"hosted": [{"room": owner.room, "label": "a\u{202e}b", "ports": []}]});
    for bytes in [
        frame(&json!({"doc": {}})),
        frame(&json!({"shell": "calc"})),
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
    let one = world.known(1);
    let owner = Owner::new(&one, &world.alan, "room", &[]);
    owner.give(&[&one]);

    let open = || {
        let (ours, theirs) = tokio::io::duplex(1 << 20);
        tokio::spawn(serve_connection(one.daemon.clone(), theirs));
        let (read, write) = tokio::io::split(ours);
        (BufReader::new(read).lines(), write)
    };
    let (mut lines, mut write) = open();
    let (_other_lines, mut other) = open();
    write
        .write_all(b"{\"id\":7,\"do\":\"hello\",\"protocol\":1}\n")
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
    let served = tokio::spawn(serve_connection(one.daemon.clone(), theirs));
    let (mut read, mut write) = tokio::io::split(ours);
    let _ = write.write_all(&[b' '; 70_000]).await;
    served.await.unwrap();
    assert_eq!(read.read(&mut [0; 10]).await.unwrap(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_firewall_follows_what_is_hosted() {
    let world = World::new(NOWHERE);
    let one = world.known(1);
    let owner = Owner::new(&one, &world.alan, "room", &[]);
    owner.give(&[&one]);
    let rules = || one.firewall.0.lock().unwrap().clone();
    let ports = |ports: &[Port]| Some(ports.iter().copied().collect());
    assert_eq!(rules(), None);
    one.on().await;
    assert_eq!(rules(), ports(&[]));
    one.host(&owner.room, "game", &[Port::Udp(GAME), Port::Tcp(GAME)]);
    until(2, "opened", || {
        rules() == ports(&[Port::Udp(GAME), Port::Tcp(GAME)])
    })
    .await;
    one.ask(json!({"do": "unhost", "label": "game"})).await.unwrap();
    until(2, "closed", || rules() == ports(&[])).await;
    one.host(&owner.room, "game", &[Port::Udp(GAME)]);
    one.ask(json!({"do": "off"})).await.unwrap();
    until(5, "taken out", || {
        rules().is_none() && one.state()["power"] == "off"
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_keeps_rooms_and_versions() {
    let world = World::new(NOWHERE);
    let (one, two) = (world.known(1), world.known(2));
    let owner = Owner::new(&one, &world.alan, "room", &[&two]);
    owner.give(&[&one]);
    let old: Vec<Envelope> = owner.documents();
    let new = owner.rooms.renew(&owner.room, &owner.key, unix_now()).unwrap();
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
        .map(|d| again.book().accept(d));
    assert!(refused.into_iter().all(|r| r == Err(alan_core::Refused::Older)));
    again.on().await;
    assert_eq!(again.state()["rooms"][0]["name"], "room");
    let down = || again.state()["problem"]["code"] == "control_down";
    until(5, "the missing service is shown", down).await;
}
