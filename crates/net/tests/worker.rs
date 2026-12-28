//! Whole daemons with the real control service, started on this PC:
//!
//!     node harness/worker.mjs        (prints when it is ready)
//!     ALAN_TEST_CONTROL=http://127.0.0.1:8791 cargo test -p alan-net --test worker -- --ignored
//!
//! Start it anew for each run: it allows each device and each address only so many requests.

mod common;

use std::time::Duration;

use alan_core::{Id, Secret, rooms::Rooms};
use alan_net::util::{new_secret, unix_now};
use common::{Device, World, connected, until};
use serde_json::{Value, json};

fn world() -> World {
    World::new(&std::env::var("ALAN_TEST_CONTROL").expect("ALAN_TEST_CONTROL is not set"))
}

/// `n` is one of those that `harness/worker.mjs` makes admins of the service.
async fn creator(world: &World, n: u8) -> Device {
    let creator = world.device(Secret::from_bytes(&[n; 32]));
    let folder = creator.folder.path();
    std::fs::write(
        folder.join("alan.key"),
        data_encoding::HEXLOWER.encode(&world.alan.to_bytes()),
    )
    .unwrap();
    let allow = json!({"do": "admin_creators", "device": creator.id, "allowed": true});
    creator.ask(allow).await.unwrap();
    creator
}

async fn room(creator: &Device, name: &str) -> Id {
    let made = creator
        .ask(json!({"do": "create_room", "name": name}))
        .await
        .unwrap();
    assert!(made["backup"].as_str().unwrap().len() > 50);
    made["room"].as_str().unwrap().parse().unwrap()
}

async fn invite(by: &Device, room: &Id) -> String {
    let asked = json!({"do": "invite", "room": room, "label": "", "hours": 24});
    by.ask(asked).await.unwrap()["link"].as_str().unwrap().into()
}

async fn friend(world: &World, link: &str, name: &str) -> Device {
    let friend = world.device(new_secret());
    friend.ask(json!({"do": "set_name", "name": name})).await.unwrap();
    friend.ask(json!({"do": "join", "code": link})).await.unwrap();
    friend
}

fn with_room<T>(device: &Device, room: &Id, read: impl FnOnce(&Rooms, &alan_core::rooms::Room) -> T) -> T {
    device.book().with_room(room, read).unwrap()
}

fn listed(device: &Device, room: &Id) -> usize {
    with_room(device, room, |_, r| r.member_list().unwrap().members.len())
}

fn code(result: Result<Value, alan_net::daemon::Failure>) -> String {
    result.unwrap_err().code
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn the_life_of_a_room() {
    let world = world();
    let one = creator(&world, 11).await;
    let home = room(&one, "home").await;
    let (to_two, to_three) = (invite(&one, &home).await, invite(&one, &home).await);
    // The creator is off while the friends join.
    let two = friend(&world, &to_two, "Two").await;
    let three = friend(&world, &to_three, "Three").await;
    assert_eq!(
        code(two.ask(json!({"do": "join", "code": "nonsense"})).await),
        "bad_code"
    );
    let again = world.device(new_secret());
    let refused = code(again.ask(json!({"do": "join", "code": to_two})).await);
    assert!(refused == "used" || refused == "not_allowed", "{refused}");
    two.on().await;
    three.on().await;
    connected(&[&two, &three]).await;
    assert_eq!(listed(&two, &home), 1);

    // The creator comes back and writes both into the list.
    one.on().await;
    connected(&[&one, &two, &three]).await;
    until(10, "the joins are merged", || {
        listed(&two, &home) == 3 && listed(&three, &home) == 3
    })
    .await;

    // Rights: a member may not invite until the rules say so.
    let asked = json!({"do": "invite", "room": home, "label": "", "hours": 1000});
    assert_eq!(code(two.ask(asked.clone()).await), "not_allowed");
    one.ask(json!({"do": "rules", "room": home, "invite": "members"}))
        .await
        .unwrap();
    let end = two.ask(asked).await.unwrap()["expires"].as_u64().unwrap();
    let shown = || two.state()["rooms"][0]["invites"][0].clone();
    until(5, "the invite is shown", || !shown().is_null()).await;
    let open = shown();
    assert_eq!(open["mine"], true);
    assert_eq!(open["expires"], end);
    assert!(end <= unix_now() + 72 * 3600 && end > unix_now() + 71 * 3600);
    let cancel = json!({"do": "cancel_invite", "room": home, "invite": open["invite"]});
    two.ask(cancel).await.unwrap();
    until(2, "the invite is gone", || shown().is_null()).await;
    assert_eq!(two.state()["rooms"][0]["may"]["remove"], false);

    // Names, `only`, removal.
    let entry = json!({"do": "set_name_entry", "room": home, "name": "game", "device": three.id});
    assert_eq!(code(two.ask(entry.clone()).await), "not_allowed");
    one.ask(entry).await.unwrap();
    until(5, "the name is known", || {
        two.book().names().iter().any(|(n, _)| n == "game.home")
    })
    .await;
    let only = json!({"do": "set_only", "room": home, "device": three.id, "only": [one.id]});
    one.ask(only).await.unwrap();
    until(3, "two and three are apart", || {
        !two.sees(&three) && one.sees(&three)
    })
    .await;
    one.ask(json!({"do": "remove_member", "room": home, "device": two.id}))
        .await
        .unwrap();
    until(1, "two is out", || !two.sees(&one)).await;
    until(5, "two hears that it is out", || {
        two.state()["rooms"][0]["dead"] == true
    })
    .await;
    let protected = json!({"do": "remove_member", "room": home, "device": one.id});
    assert_eq!(code(one.ask(protected).await), "protected");

    let overview = one.ask(json!({"do": "admin_overview"})).await.unwrap();
    let shown = overview["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == home.to_string());
    assert_eq!(shown.unwrap()["members"], 2);
    assert_eq!(
        code(three.ask(json!({"do": "admin_overview"})).await),
        "not_allowed"
    );
    one.ask(json!({"do": "delete_room", "room": home})).await.unwrap();
    until(5, "three hears that the room is gone", || {
        three.state()["rooms"][0]["dead"] == true
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn two_admins_at_once_settle() {
    let world = world();
    let one = creator(&world, 12).await;
    let home = room(&one, "admins").await;
    let two = friend(&world, &invite(&one, &home).await, "Two").await;
    one.on().await;
    two.on().await;
    until(15, "two is listed", || {
        listed(&one, &home) == 2 && listed(&two, &home) == 2
    })
    .await;
    one.ask(json!({"do": "rules", "room": home, "admins": [one.id, two.id]}))
        .await
        .unwrap();
    until(5, "two is an admin", || {
        two.state()["rooms"][0]["role"] == "admin"
    })
    .await;

    let entry = |name: String| json!({"do": "set_name_entry", "room": home, "name": name, "device": one.id});
    for n in 0..4 {
        let (a, b) = tokio::join!(one.ask(entry(format!("a{n}"))), two.ask(entry(format!("b{n}"))));
        a.unwrap();
        b.unwrap();
    }
    let names = |d: &Device| with_room(d, &home, |_, r| r.names().unwrap().len());
    until(5, "both changes are kept", || {
        names(&one) == 8 && names(&two) == 8
    })
    .await;
    // Joins that both want to write into the list.
    for n in 0..3 {
        friend(&world, &invite(&two, &home).await, &format!("F{n}")).await;
    }
    until(20, "all joins are merged", || {
        listed(&one, &home) == 5 && listed(&two, &home) == 5
    })
    .await;
    one.ask(json!({"do": "delete_room", "room": home})).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn known_rooms_work_while_the_service_is_away() {
    let mut world = world();
    let one = creator(&world, 13).await;
    let home = room(&one, "away").await;
    let two = friend(&world, &invite(&one, &home).await, "Two").await;
    let (key, folder) = (two.book().device().clone(), two.folder);
    drop(two.daemon);
    tokio::time::sleep(Duration::from_secs(1)).await;
    world.control = common::NOWHERE.into();
    let copy = tempfile::tempdir().unwrap();
    for file in ["rooms.json", "settings.json"] {
        std::fs::copy(folder.path().join(file), copy.path().join(file)).unwrap();
    }
    let two = world.device_in(copy, key);
    one.on().await;
    two.on().await;
    connected(&[&one, &two]).await;
    assert_eq!(
        code(
            two.ask(json!({"do": "invite", "room": home, "label": "", "hours": 1}))
                .await
        ),
        "control_down"
    );
    one.ask(json!({"do": "delete_room", "room": home})).await.unwrap();
}
