//! The relay that a device runs for its rooms, and strangers in front of it.

mod common;

use std::{net::Ipv4Addr, time::Duration};

use alan_core::Secret;
use alan_net::{
    serve::{For, serve},
    util::{endpoint_key, new_secret, unix_now},
};
use common::{NOWHERE, Owner, World, free_port, until};
use iroh::{Endpoint, RelayMap, RelayMode, RelayUrl, Watcher, endpoint::presets};
use tokio::{io::AsyncReadExt, net::TcpStream, sync::watch, time::timeout};

async fn endpoint(key: &Secret, relay: &RelayUrl) -> Endpoint {
    let builder = Endpoint::builder(presets::Minimal)
        .relay_mode(RelayMode::Custom(RelayMap::from(relay.clone())))
        .secret_key(endpoint_key(key));
    builder.bind().await.unwrap()
}

fn is_in(endpoint: &Endpoint) -> bool {
    endpoint
        .home_relay_status()
        .get()
        .iter()
        .any(|s| s.is_connected())
}

struct Relay {
    running: watch::Sender<Option<u16>>,
    port: u16,
    url: RelayUrl,
}

fn relay() -> Relay {
    let port = free_port();
    Relay {
        running: watch::Sender::new(None),
        port,
        url: format!("http://127.0.0.1:{port}").parse().unwrap(),
    }
}

/// `one` owns a room with `two` in it, and is in a room of `two` with `three`.
#[tokio::test(flavor = "multi_thread")]
async fn only_members_of_own_rooms_may_use_it_and_only_while_they_are() {
    let world = World::new(NOWHERE);
    let keys = [(); 3].map(|()| new_secret());
    let devices = [1, 2, 3].map(|n| {
        let key = Secret::from_bytes(&keys[n - 1].to_bytes());
        let device = world.device(key);
        let ip = Ipv4Addr::new(10, 213, 1, n as u8);
        device.book().registered(common::address(&device.id, ip)).unwrap();
        device
    });
    let [one, two, three] = &devices;
    let mut own = Owner::new(one, &world.alan, "own", &[two]);
    own.give(&[one]);
    one.book().store.save_room_key(&own.key).unwrap();
    Owner::new(two, &world.alan, "other", &[one, three]).give(&[one]);

    let Relay { running, port, url } = relay();
    let book = one.book().clone();
    let task = tokio::spawn(async move { serve(book, For::OwnRooms, port, &running).await });
    let member = endpoint(&keys[1], &url).await;
    let not_of_own = endpoint(&keys[2], &url).await;
    let stranger = endpoint(&new_secret(), &url).await;
    until(10, "the member is in", || is_in(&member)).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(!is_in(&not_of_own) && !is_in(&stranger));

    let removal = own
        .rooms
        .remove(&own.room, &own.key, &two.id, unix_now())
        .unwrap();
    removal.iter().for_each(|d| own.take(d));
    one.accept(&removal);
    until(5, "the member is out", || !is_in(&member)).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(!is_in(&member));
    task.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn strangers_cannot_fill_it() {
    let world = World::new(NOWHERE);
    let one = world.known(1);
    let key = new_secret();
    let two = world.device(Secret::from_bytes(&key.to_bytes()));
    two.book()
        .registered(common::address(&two.id, Ipv4Addr::new(10, 213, 1, 2)))
        .unwrap();
    Owner::new(&one, &world.alan, "room", &[&two]).give(&[&one]);
    let Relay { running, port, url } = relay();
    let book = one.book().clone();
    let mut up = running.subscribe();
    let task = tokio::spawn(async move { serve(book, For::AllRooms, port, &running).await });
    timeout(Duration::from_secs(5), up.wait_for(Option::is_some))
        .await
        .unwrap()
        .unwrap();

    // More than there are places, and new ones all the time. They say nothing.
    let mut all = Vec::new();
    for _ in 0..400 {
        all.push(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
    }
    let more = tokio::spawn(async move {
        let mut held = Vec::new();
        loop {
            held.extend(TcpStream::connect(("127.0.0.1", port)).await);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    tokio::time::sleep(Duration::from_secs(2)).await;
    let member = endpoint(&key, &url).await;
    until(20, "the member is in", || is_in(&member)).await;
    let ended = async {
        for stream in &mut all {
            let _ = stream.read(&mut [0; 1]).await;
        }
    };
    timeout(Duration::from_secs(8), ended)
        .await
        .expect("the silent ones are put out");
    assert!(is_in(&member));
    more.abort();
    task.abort();
}
