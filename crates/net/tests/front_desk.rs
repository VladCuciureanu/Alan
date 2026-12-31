//! Whole daemons with the real front desk, started on this PC, and a second one:
//!
//!     node tests/front-desk.mjs        (prints when it is ready)
//!     node tests/front-desk.mjs 8792
//!     ALAN_TEST_CONTROL=http://127.0.0.1:8791 ALAN_TEST_CONTROL_2=http://127.0.0.1:8792 \
//!         cargo test -p alan-net --test front_desk -- --ignored
//!
//! Start them anew for each run: they allow each device and each address only so many requests.

mod common;

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
    time::Duration,
};

use alan_core::{
    Id, Secret,
    code::{Code, InviteCode},
    documents::Join,
    envelope::Signed,
    rooms::Rooms,
};
use alan_net::{
    daemon::Failure,
    util::{fill, new_secret, unix_now},
};
use common::{Device, World, connected, dial, frame, twins, until};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

fn world() -> World {
    World::new(&std::env::var("ALAN_TEST_CONTROL").expect("ALAN_TEST_CONTROL is not set"))
}

/// Which is not to be disturbed by a front desk that takes no invites for a while.
static SECOND: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn second_world() -> World {
    World::new(&std::env::var("ALAN_TEST_CONTROL_2").expect("ALAN_TEST_CONTROL_2 is not set"))
}

/// The code, but over the address that this world uses, which can be a tap's.
fn over(world: &World, code: &str) -> String {
    let mut code = Code::parse(code).unwrap();
    match &mut code {
        Code::Setup { desk, .. } | Code::OwnerBackup { desk, .. } => desk.address = world.desk.clone(),
        Code::Pass(pass) => pass.desk.address = world.desk.clone(),
        _ => panic!("{code:?}"),
    }
    code.link()
}

/// An owner of the front desk. The first one sets it up, and the others come with its backup code.
async fn creator(world: &World, n: u8) -> Device {
    static BACKUPS: tokio::sync::Mutex<BTreeMap<Id, String>> = tokio::sync::Mutex::const_new(BTreeMap::new());
    let creator = world.device(Secret::from_bytes(&[n; 32]));
    let (link, desk) = setup_link(world);
    let mut backups = BACKUPS.lock().await;
    let code = match backups.get(&desk) {
        Some(backup) => over(world, backup),
        None => link,
    };
    let added = creator
        .ask(json!({"do": "add_desk", "code": code}))
        .await
        .unwrap();
    assert_eq!(added["desk"], json!(desk));
    if let Some(backup) = added["backup"].as_str() {
        backups.insert(desk, backup.into());
    }
    creator
}

/// As `tests/front-desk.mjs` has written it, and the key of the front desk.
fn setup_link(world: &World) -> (String, Id) {
    let real = match world.desk.as_str() {
        second if Ok(second.into()) == std::env::var("ALAN_TEST_CONTROL_2") => second.to_string(),
        _ => std::env::var("ALAN_TEST_CONTROL").unwrap(),
    };
    let port = real.rsplit(':').next().unwrap();
    let link = std::fs::read_to_string(format!("../../tests/run/front-desk-{port}/setup-link")).unwrap();
    (over(world, &link), Code::parse(&link).unwrap().desk().id)
}

fn desk_of(device: &Device) -> Value {
    json!(device.book().desks()[0].id)
}

async fn add(world: &World, code: &str) -> (Device, Result<Value, Failure>) {
    let device = world.device(new_secret());
    let added = device.ask(json!({"do": "add_desk", "code": code})).await;
    (device, added)
}

async fn pass(owner: &Device, uses: u32, create: bool, note: &str) -> (Value, String) {
    let asked = json!({
        "do": "make_pass", "desk": desk_of(owner), "name": "Pangolindesk", "uses": uses, "days": 7,
        "create": create, "note": note,
    });
    let made = owner.ask(asked).await.unwrap();
    (made["pass"].clone(), made["link"].as_str().unwrap().into())
}

async fn passes(owner: &Device) -> Vec<Value> {
    let asked = json!({"do": "passes", "desk": desk_of(owner)});
    owner.ask(asked).await.unwrap()["passes"]
        .as_array()
        .unwrap()
        .clone()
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
    friend_with(world, link, name, new_secret()).await
}

async fn friend_with(world: &World, link: &str, name: &str, key: Secret) -> Device {
    let friend = world.device(key);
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

fn code(result: Result<Value, Failure>) -> String {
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
    let entry = json!({"do": "set_site", "room": home, "name": "game", "device": three.id});
    assert_eq!(code(two.ask(entry.clone()).await), "not_allowed");
    let site = one.ask(entry).await.unwrap()["site"].clone();
    let knows = |name: &str| two.book().names().iter().any(|(n, _)| n == name);
    // Each has one from the start, of the own name.
    let own = one.state()["rooms"][0]["members"].as_array().unwrap().clone();
    for member in &own {
        let full = member["full"].as_str().unwrap();
        assert!(full.ends_with(".home.alan"), "{full}");
        until(5, "the own name is known", || {
            knows(full.trim_end_matches(".alan"))
        })
        .await;
    }
    until(5, "the name is known", || knows("game.home")).await;
    let changed = json!({"do": "set_site", "room": home, "site": site, "name": "play", "device": three.id});
    one.ask(changed).await.unwrap();
    until(5, "the name has changed", || {
        knows("play.home") && !knows("game.home")
    })
    .await;
    one.ask(json!({"do": "remove_site", "room": home, "site": site}))
        .await
        .unwrap();
    until(5, "the name is gone", || !knows("play.home")).await;
    let only = json!({"do": "set_only", "room": home, "device": three.id, "only": [one.id]});
    one.ask(only).await.unwrap();
    until(3, "two and three are apart", || {
        !two.sees(&three) && one.sees(&three)
    })
    .await;
    let machine = json!({"do": "set_machine", "room": home, "device": three.id, "machine": true});
    assert_eq!(code(two.ask(machine.clone()).await), "not_allowed");
    one.ask(machine).await.unwrap();
    until(5, "three is a machine", || {
        let state = two.state();
        let members = state["rooms"][0]["members"].as_array().unwrap();
        members
            .iter()
            .any(|m| m["id"] == json!(three.id) && m["machine"] == true)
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

    let overview = one
        .ask(json!({"do": "admin_overview", "desk": desk_of(&one)}))
        .await
        .unwrap();
    let shown = overview["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == home.to_string());
    assert_eq!(shown.unwrap()["members"], 2);
    let listed = json!({"do": "passes", "desk": desk_of(&one)});
    assert_eq!(overview["passes"], one.ask(listed).await.unwrap()["passes"]);
    assert_eq!(
        code(
            three
                .ask(json!({"do": "admin_overview", "desk": desk_of(&three)}))
                .await
        ),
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

    let entry = |name: String| json!({"do": "set_site", "room": home, "name": name, "device": one.id});
    for n in 0..4 {
        let (a, b) = tokio::join!(one.ask(entry(format!("a{n}"))), two.ask(entry(format!("b{n}"))));
        a.unwrap();
        b.unwrap();
    }
    let names = |d: &Device| d.state()["rooms"][0]["sites"].as_array().unwrap().len();
    until(5, "both changes are kept", || {
        names(&one) == 8 && names(&two) == 8
    })
    .await;
    // Joins that both want to write into the list, two of them with the same address.
    let (first, second) = (invite(&two, &home).await, invite(&two, &home).await);
    let [a, b] = twins();
    let (a, b) = tokio::join!(
        friend_with(&world, &first, "A", a),
        friend_with(&world, &second, "B", b)
    );
    friend(&world, &invite(&two, &home).await, "C").await;
    until(20, "all joins are merged", || {
        listed(&one, &home) == 5 && listed(&two, &home) == 5
    })
    .await;
    let addresses = |d: &Device| [d.address_of(&a), d.address_of(&b)];
    assert_ne!(addresses(&one)[0], addresses(&one)[1]);
    until(5, "both admins know them by the same addresses", || {
        addresses(&one) == addresses(&two)
    })
    .await;
    a.on().await;
    b.on().await;
    connected(&[&a, &b]).await;
    one.ask(json!({"do": "delete_room", "room": home})).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn known_rooms_work_while_the_front_desk_is_away() {
    let tap = tap(std::env::var("ALAN_TEST_CONTROL").unwrap()).await;
    let world = World::new(&tap.address);
    let one = creator(&world, 13).await;
    let home = room(&one, "away").await;
    let two = friend(&world, &invite(&one, &home).await, "Two").await;
    // Nobody gets through from here on.
    tap.most.store(1, Relaxed);
    one.on().await;
    two.ask(json!({"do": "on"})).await.unwrap();
    connected(&[&one, &two]).await;
    let asked = json!({"do": "invite", "room": home, "label": "", "hours": 1});
    assert_eq!(code(two.ask(asked).await), "desk_down");
    until(5, "it is said", || two.state()["problem"]["code"] == "desk_down").await;
    assert!(two.sees(&one));
    tap.most.store(0, Relaxed);
    until(70, "it is back", || two.state()["problem"].is_null()).await;
    one.ask(json!({"do": "delete_room", "room": home})).await.unwrap();
}

/// Somebody with an invite shows a join only to the owner, not to the service, which refuses every list with it.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn a_join_past_the_service_stops_no_change() {
    let world = world();
    let one = creator(&world, 14).await;
    let home = room(&one, "home").await;
    let two = friend(&world, &invite(&one, &home).await, "Two").await;
    let bad = invite(&one, &home).await;
    one.on().await;
    until(15, "two is listed", || listed(&one, &home) == 2).await;

    let other = new_secret();
    let code = InviteCode::parse(&bad).unwrap();
    let invite = with_room(&one, &home, |_, r| r.documents()).into_iter();
    let made = |d| code.join(&d, &other, "x", false, &mut fill).ok();
    let (join, _) = invite.filter(|d| d.kind == "invite").find_map(made).unwrap();
    let (_endpoint, connection) = dial(&world, &other, &one).await;
    let mut stream = connection.open_uni().await.unwrap();
    for part in [
        json!({"hello": {"format": 3, "rooms": [home]}}),
        json!({"doc": join}),
    ] {
        stream.write_all(&frame(&part)).await.unwrap();
    }
    until(5, "the owner has the join", || one.book().permits(&other.id())).await;

    let remove = |id: Id| json!({"do": "remove_member", "room": home, "device": id});
    one.ask(json!({"do": "rules", "room": home, "invite": "owner"}))
        .await
        .unwrap();
    assert!(!one.book().permits(&other.id()), "the change left it out");
    one.ask(remove(two.id)).await.unwrap();
    assert_eq!(listed(&one, &home), 1);
    assert!(!one.book().permits(&two.id));
    one.ask(json!({"do": "delete_room", "room": home})).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn strangers_do_not_use_up_the_requests() {
    let world = world();
    let one = creator(&world, 20).await;
    let home = room(&one, "home").await;
    let two = friend(&world, &invite(&one, &home).await, "Two").await;
    one.on().await;
    until(15, "two is listed", || listed(&one, &home) == 2).await;
    let name = data_encoding::BASE64.encode(&[0; 28 + 32 + 16]);
    let end = tokio::time::Instant::now() + Duration::from_secs(60);
    while tokio::time::Instant::now() < end {
        let (_endpoint, connection) = dial(&world, &new_secret(), &one).await;
        let Ok(mut stream) = connection.open_uni().await else {
            continue;
        };
        let hello = json!({"hello": {"format": 3, "rooms": [home]}});
        let _ = stream.write_all(&frame(&hello)).await;
        while connection.close_reason().is_none() {
            let (invite, device) = (new_secret(), new_secret());
            let join = Signed::new(Join::new(home, invite.id(), &device, name.clone()), &invite);
            let _ = stream
                .write_all(&frame(&json!({"doc": join.unwrap().into_envelope()})))
                .await;
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        assert!(one.state()["problem"].is_null(), "{}", one.state()["problem"]);
    }
    one.ask(json!({"do": "remove_member", "room": home, "device": two.id}))
        .await
        .unwrap();
    one.ask(json!({"do": "delete_room", "room": home})).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn a_member_who_was_offline_during_a_removal() {
    let world = world();
    let one = creator(&world, 16).await;
    let home = room(&one, "before").await;
    let two = friend(&world, &invite(&one, &home).await, "Two").await;
    let three = friend(&world, &invite(&one, &home).await, "Three").await;
    for device in [&one, &two, &three] {
        device.on().await;
    }
    connected(&[&one, &two, &three]).await;
    until(15, "all are listed", || {
        [&one, &two, &three].iter().all(|d| listed(d, &home) == 3)
    })
    .await;
    for device in [&two, &three] {
        device.ask(json!({"do": "off"})).await.unwrap();
        until(5, "off", || device.state()["power"] == "off").await;
    }

    one.ask(json!({"do": "remove_member", "room": home, "device": three.id}))
        .await
        .unwrap();
    one.ask(json!({"do": "rules", "room": home, "name": "after"}))
        .await
        .unwrap();
    // The removed one first, and alone with what it knows.
    three.on().await;
    until(5, "three hears it", || three.state()["rooms"][0]["dead"] == true).await;
    assert!(!one.sees(&three));
    two.on().await;
    connected(&[&one, &two]).await;
    let name = |d: &Device| d.state()["rooms"][0]["name"].clone();
    until(5, "two reads the new name", || name(&two) == "after").await;
    assert!(!two.book().permits(&three.id));
    assert_eq!(name(&three), "before");
    let secret = |d: &Device| with_room(d, &home, |_, r| r.current_secret().map(|s| s.id()));
    assert!(secret(&one).is_some() && secret(&one) == secret(&two) && secret(&three) != secret(&one));

    // Another invite does not bring it back.
    let refused = three
        .ask(json!({"do": "join", "code": invite(&one, &home).await}))
        .await;
    assert_eq!(code(refused), "not_allowed");
    one.ask(json!({"do": "delete_room", "room": home})).await.unwrap();
}

/// One device in two rooms at two front desks, with a friend in each, who both have the same address.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn two_front_desks_at_once() {
    let first = world();
    let _alone = SECOND.lock().await;
    let mut second = second_world();
    second.lookup = first.lookup.clone();
    let one = creator(&first, 17).await;
    let host = creator(&second, 17 + 1).await;
    let (here, there) = (room(&one, "same").await, room(&host, "same").await);
    let [two, three] = twins();
    let two = friend_with(&first, &invite(&one, &here).await, "Friend", two).await;
    let three = friend_with(&second, &invite(&host, &there).await, "Friend", three).await;
    one.ask(json!({"do": "join", "code": invite(&host, &there).await}))
        .await
        .unwrap();
    for device in [&one, &two, &three, &host] {
        device.on().await;
    }
    connected(&[&one, &two]).await;
    connected(&[&one, &three, &host]).await;
    assert!(!two.sees(&three) && !two.sees(&host));
    until(15, "all are listed", || {
        listed(&one, &here) == 2 && listed(&one, &there) == 3
    })
    .await;

    let state = one.state();
    let (rooms, desks) = (&state["rooms"], state["desks"].as_array().unwrap());
    assert_eq!(
        (&rooms[0]["name"], &rooms[1]["name"]),
        (&json!("same"), &json!("same (2)"))
    );
    assert_eq!(desks.len(), 2);
    assert!(desks.iter().all(|d| d["up"] == true));
    assert_ne!(rooms[0]["desk"], rooms[1]["desk"]);
    assert_eq!(two.ip(), three.ip());
    let shown = |id: &Id| {
        let members = [&rooms[0], &rooms[1]]
            .into_iter()
            .flat_map(|r| r["members"].as_array().unwrap());
        members
            .filter(|m| m["id"] == json!(id))
            .map(|m| m["ip"].clone())
            .next()
            .unwrap()
    };
    assert_ne!(shown(&two.id), shown(&three.id));

    // The same name in both rooms
    for (by, room) in [(&one, &here), (&host, &there)] {
        let site = json!({"do": "set_site", "room": room, "name": "map", "device": by.id});
        by.ask(site).await.unwrap();
    }
    let names = |d: &Device| {
        d.book()
            .names()
            .iter()
            .map(|(n, _)| n.to_string())
            .collect::<Vec<_>>()
    };
    until(5, "both are known", || {
        names(&one).iter().filter(|n| n.starts_with("map.")).count() == 2
    })
    .await;

    // Each room is told only to its own front desk.
    one.ask(json!({"do": "delete_room", "room": here})).await.unwrap();
    until(5, "one of them is gone", || {
        one.state()["rooms"].as_array().unwrap().len() == 1
    })
    .await;
    assert!(one.sees(&three));
    host.ask(json!({"do": "delete_room", "room": there}))
        .await
        .unwrap();
}

/// Stands between the devices and the front desk, writes everything down, and can cut the connections.
struct Tap {
    address: String,
    heard: Arc<Mutex<Vec<Vec<u8>>>>,
    /// Every connection ends after so many bytes; 0 for never.
    most: Arc<AtomicUsize>,
    cuts: Arc<AtomicUsize>,
}

async fn tap(target: String) -> Tap {
    let target = target.strip_prefix("http://").unwrap().to_string();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let tap = Tap {
        address,
        heard: Arc::default(),
        most: Arc::default(),
        cuts: Arc::default(),
    };
    let (heard, most, cuts) = (tap.heard.clone(), tap.most.clone(), tap.cuts.clone());
    tokio::spawn(async move {
        while let Ok((near, _)) = listener.accept().await {
            let Ok(far) = TcpStream::connect(&target).await else {
                continue;
            };
            let ((near_read, near_write), (far_read, far_write)) = (near.into_split(), far.into_split());
            let cut = Arc::new(AtomicBool::new(false));
            let passed = Arc::new(AtomicUsize::new(0));
            for (mut read, mut write) in [(near_read, far_write), (far_read, near_write)] {
                let (heard, most, cuts) = (heard.clone(), most.clone(), cuts.clone());
                let (cut, passed) = (cut.clone(), passed.clone());
                tokio::spawn(async move {
                    let (mut all, mut part) = (Vec::new(), vec![0; 4096]);
                    loop {
                        let look = Duration::from_millis(20);
                        let n = match tokio::time::timeout(look, read.read(&mut part)).await {
                            Err(_) if !cut.load(Relaxed) => continue,
                            Ok(Ok(n)) if n > 0 && !cut.load(Relaxed) => n,
                            _ => break,
                        };
                        all.extend_from_slice(&part[..n]);
                        let (most, before) = (most.load(Relaxed), passed.fetch_add(n, Relaxed));
                        let left = if most == 0 {
                            n
                        } else {
                            n.min(most.saturating_sub(before))
                        };
                        if write.write_all(&part[..left]).await.is_err() {
                            break;
                        }
                        if left < n {
                            cuts.fetch_add(1, Relaxed);
                            break;
                        }
                    }
                    cut.store(true, Relaxed);
                    heard.lock().unwrap().push(all);
                });
            }
        }
    });
    tap
}

/// What was said in a recorded connection, without the masks.
fn unmasked(recorded: &[u8]) -> Vec<u8> {
    let start = recorded
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(0, |at| at + 4);
    let (mut said, mut rest) = (recorded[..start].to_vec(), &recorded[start..]);
    while rest.len() > 2 {
        let masked = rest[1] & 0x80 != 0;
        let (length, mut at) = match rest[1] & 0x7f {
            126 if rest.len() > 4 => (usize::from(u16::from_be_bytes([rest[2], rest[3]])), 4),
            127 if rest.len() > 10 => (u64::from_be_bytes(rest[2..10].try_into().unwrap()) as usize, 10),
            n => (usize::from(n), 2),
        };
        let mut mask = [0; 4];
        if masked && rest.len() >= at + 4 {
            mask.copy_from_slice(&rest[at..at + 4]);
            at += 4;
        }
        let end = (at + length).min(rest.len());
        let payload = rest[at.min(end)..end].iter().enumerate();
        said.extend(payload.map(|(n, byte)| byte ^ mask[n % 4]));
        said.push(b'\n');
        rest = &rest[end..];
    }
    said
}

/// The bytes themselves, and what they are in base64, also where a text is cut in pieces.
fn finds(all: &[u8], wanted: &str) -> bool {
    let has = |bytes: &[u8]| {
        let wide: Vec<u8> = wanted.bytes().flat_map(|b| [b, 0]).collect();
        let lower = bytes.to_ascii_lowercase();
        [wanted.as_bytes(), &wide]
            .iter()
            .any(|w| lower.windows(w.len()).any(|part| part == *w))
    };
    let is_base64 = |b: &u8| b.is_ascii_alphanumeric() || b"+/".contains(b);
    let runs = all.split(|b| !is_base64(b)).filter(|run| run.len() >= 16);
    let decoded = |run: &[u8]| {
        (0..4).any(|from| {
            let part = &run[from..];
            let part = &part[..part.len() / 4 * 4];
            let end = data_encoding::BASE64_NOPAD.decode(&run[from..]);
            [data_encoding::BASE64.decode(part), end]
                .into_iter()
                .flatten()
                .any(|bytes| has(&bytes))
        })
    };
    has(all) || runs.into_iter().any(decoded)
}

/// All names that a room can have, and then everything that the front desk was told, said and keeps.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn the_front_desk_sees_no_name() {
    let target = std::env::var("ALAN_TEST_CONTROL").unwrap();
    let port = target.rsplit(':').next().unwrap().to_string();
    let tap = tap(target).await;
    let world = World::new(&tap.address);
    let one = creator(&world, 19).await;
    one.ask(json!({"do": "set_name", "name": "Xylophon"}))
        .await
        .unwrap();
    let home = room(&one, "quokkahome").await;
    let asked = json!({"do": "invite", "room": home, "label": "Wombatlabel", "hours": 24});
    let link = one.ask(asked).await.unwrap()["link"]
        .as_str()
        .unwrap()
        .to_string();
    let two = friend(&world, &link, "Zebrafriend").await;
    let unused = json!({"do": "invite", "room": home, "label": "Dingolabel", "hours": 24});
    let unused = one.ask(unused).await.unwrap()["link"]
        .as_str()
        .unwrap()
        .to_string();
    one.on().await;
    two.on().await;
    connected(&[&one, &two]).await;
    until(15, "two is listed", || listed(&one, &home) == 2).await;
    let site = json!({"do": "set_site", "room": home, "name": "gnusite", "device": two.id});
    one.ask(site).await.unwrap();
    let game =
        json!({"do": "host", "room": home, "label": "Lemurgame", "ports": [{"proto": "udp", "port": 3979}]});
    two.ask(game).await.unwrap();
    let relays = alan_core::RulesChange {
        relays: Some(vec!["http://ibexrelay.example:3340".into()]),
        ..Default::default()
    };
    let build = |rooms: &Rooms, key: &dyn alan_core::Signer, now| {
        rooms.change_rules(key, relays.clone(), now, &mut fill)
    };
    one.daemon.keeper().unwrap().change(&home, build).await.unwrap();
    one.ask(json!({"do": "rules", "room": home, "name": "ocelothome"}))
        .await
        .unwrap();
    let three = friend(&world, &unused, "Yakfriend").await;
    until(15, "three is listed", || listed(&one, &home) == 3).await;
    one.ask(json!({"do": "remove_member", "room": home, "device": three.id}))
        .await
        .unwrap();
    let (_, by_pass) = pass(&one, 2, true, "Narwhalnote").await;
    let (four, added) = add(&world, &by_pass).await;
    added.unwrap();
    assert_eq!(four.now().await["desks"][0]["name"], "Pangolindesk");
    assert_eq!(passes(&one).await[0]["note"], "Narwhalnote");
    // The friends have it all.
    let shown = two.state().to_string();
    until(5, "two sees the new name", || {
        two.state()["rooms"][0]["name"] == "ocelothome"
    })
    .await;
    for name in ["Xylophon", "Zebrafriend", "gnusite", "Lemurgame"] {
        assert!(shown.contains(name), "{name}");
    }

    let mut kept = Vec::new();
    let mut folders = vec![std::path::PathBuf::from(format!(
        "../../tests/run/front-desk-{port}"
    ))];
    while let Some(folder) = folders.pop() {
        for file in std::fs::read_dir(folder).unwrap() {
            let path = file.unwrap().path();
            match path.is_dir() {
                true => folders.push(path),
                false => kept.push((path.display().to_string(), std::fs::read(&path).unwrap())),
            }
        }
    }
    for device in [&one, &two] {
        device.ask(json!({"do": "off"})).await.unwrap();
    }
    // The connections end a while after the last request.
    tokio::time::sleep(Duration::from_secs(25)).await;
    let said: Vec<Vec<u8>> = tap
        .heard
        .lock()
        .unwrap()
        .iter()
        .map(|all| unmasked(all))
        .collect();
    let bytes: usize = kept.iter().map(|(_, all)| all.len()).sum();
    eprintln!("{} files, {bytes} bytes; {} recordings", kept.len(), said.len());

    // The search finds what is there: ids stand only inside the signed documents, in base64.
    let inside = format!("\"id\":\"{}\"", two.id);
    assert!(kept.iter().any(|(_, all)| finds(all, &inside)));
    assert!(said.iter().any(|all| finds(all, &inside)));
    assert!(finds(
        data_encoding::BASE64.encode(b"xx quokkahome").as_bytes(),
        "quokkahome"
    ));
    for name in [
        "xylophon",
        "quokkahome",
        "wombatlabel",
        "zebrafriend",
        "dingolabel",
        "gnusite",
        "lemurgame",
        "ibexrelay",
        "ocelothome",
        "yakfriend",
        "narwhalnote",
        "pangolindesk",
    ] {
        for (file, all) in &kept {
            assert!(!finds(all, name), "{name} in {file}");
        }
        assert!(!said.iter().any(|all| finds(all, name)), "{name} was said");
    }
    // Nor the invites' keys, which would open all of it.
    let code = InviteCode::parse(&link).unwrap();
    let key = data_encoding::HEXLOWER.encode(&code.key.to_bytes());
    assert!(!kept.iter().any(|(_, all)| finds(all, &key)) && !said.iter().any(|all| finds(all, &key)));
    // Nor the key of a pass.
    let Ok(Code::Pass(code)) = Code::parse(&by_pass) else {
        panic!()
    };
    let key = data_encoding::HEXLOWER.encode(&code.key.to_bytes());
    assert!(!kept.iter().any(|(_, all)| finds(all, &key)) && !said.iter().any(|all| finds(all, &key)));
}

/// However the line breaks, at any byte: nothing is lost or doubled, and in the end all have the same.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn connections_that_break_all_the_time() {
    let tap = tap(std::env::var("ALAN_TEST_CONTROL").unwrap()).await;
    let world = World::new(&tap.address);
    let one = creator(&world, 15).await;
    let home = room(&one, "shaky").await;
    let two = friend(&world, &invite(&one, &home).await, "Two").await;
    one.on().await;
    two.on().await;
    until(15, "two is listed", || {
        listed(&one, &home) == 2 && listed(&two, &home) == 2
    })
    .await;

    let sites = |d: &Device| d.state()["rooms"][0]["sites"].as_array().unwrap().len();
    for (n, most) in [900, 2500, 4000, 5500, 7000].into_iter().enumerate() {
        tap.most.store(most, Relaxed);
        let id = data_encoding::HEXLOWER.encode(&[n as u8 + 1; 16]);
        let site =
            json!({"do": "set_site", "room": home, "site": id, "name": format!("site{n}"), "device": one.id});
        // What breaks off is tried again by the user, now and then, and the last time over a good line.
        for tries in 0..4 {
            if tries == 3 {
                tap.most.store(0, Relaxed);
            }
            if one.ask(site.clone()).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        assert!(sites(&one) <= n + 1);
    }
    tap.most.store(0, Relaxed);
    let cuts = tap.cuts.load(Relaxed);
    assert!(cuts >= 5, "{cuts} cuts");
    until(70, "both have all", || sites(&one) == 5 && sites(&two) == 5).await;
    let versions = |d: &Device| with_room(d, &home, |_, r| r.versions());
    until(70, "of the same version", || versions(&one) == versions(&two)).await;
    one.ask(json!({"do": "delete_room", "room": home})).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn passes_let_in_as_many_as_they_say() {
    let world = world();
    let one = creator(&world, 21).await;
    let (id, link) = pass(&one, 1, true, "for Ana").await;
    let (two, added) = add(&world, &link).await;
    assert_eq!(added.unwrap(), json!({"desk": desk_of(&one)}));
    let shown = two.now().await["desks"][0].clone();
    assert_eq!(shown["name"], "Pangolindesk");
    assert_eq!((&shown["create"], &shown["owner"]), (&json!(true), &json!(false)));
    let read = two.ask(json!({"do": "read_code", "text": link})).await.unwrap();
    assert_eq!(read["words"], shown["words"]);
    assert_eq!((&read["kind"], &read["known"]), (&json!("pass"), &json!(true)));
    room(&two, "from-a-pass").await;
    // The same device again takes no second use, and nobody else gets the first.
    two.ask(json!({"do": "add_desk", "code": link})).await.unwrap();
    let (late, refused) = add(&world, &link).await;
    assert_eq!(code(refused), "not_let_in");
    assert_eq!(late.now().await["desks"], json!([]));
    let listed = |all: Vec<Value>| all.into_iter().find(|p| p["pass"] == id);
    let shown = listed(passes(&one).await).unwrap();
    assert_eq!((&shown["used"], &shown["note"]), (&json!(1), &json!("for Ana")));

    // Withdrawn, never known, and of another front desk: the same answer to all that reach this one.
    let (id, link) = pass(&one, 5, false, "").await;
    let close = json!({"do": "close_pass", "desk": desk_of(&one), "pass": id});
    assert_eq!(code(two.ask(close.clone()).await), "not_allowed");
    one.ask(close).await.unwrap();
    assert_eq!(code(add(&world, &link).await.1), "not_let_in");
    let Ok(Code::Pass(mut other)) = Code::parse(&link) else {
        panic!()
    };
    other.key = new_secret();
    assert_eq!(
        code(add(&world, &Code::Pass(other.clone()).link()).await.1),
        "not_let_in"
    );
    other.desk.id = new_secret().id();
    assert_eq!(code(add(&world, &Code::Pass(other).link()).await.1), "not_let_in");

    // A pass without the right to create rooms gives none.
    let (_, link) = pass(&one, 1, false, "").await;
    let (three, added) = add(&world, &link).await;
    added.unwrap();
    let asked = json!({"do": "create_room", "name": "none"});
    assert_eq!(code(three.ask(asked).await), "not_allowed");
    let make = json!({
        "do": "make_pass", "desk": desk_of(&three), "name": "x", "uses": 1, "days": 1, "create": true, "note": "",
    });
    assert_eq!(code(three.ask(make).await), "not_allowed");
    three
        .ask(json!({"do": "forget_desk", "desk": desk_of(&three)}))
        .await
        .unwrap();
    assert_eq!(three.now().await["desks"], json!([]));
    let forget = json!({"do": "forget_desk", "desk": desk_of(&two)});
    assert_eq!(code(two.ask(forget).await), "has_rooms");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn one_of_two_gets_the_last_use() {
    let world = world();
    let one = creator(&world, 22).await;
    for _ in 0..3 {
        let (_, link) = pass(&one, 1, false, "").await;
        let ((_, a), (_, b)) = tokio::join!(add(&world, &link), add(&world, &link));
        assert!(a.is_ok() != b.is_ok(), "{a:?} {b:?}");
        assert_eq!(code(if a.is_ok() { b } else { a }), "not_let_in");
    }
}

/// Alan is off, and whoever saves the backup code takes longer than an unused connection lasts.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn an_owner_stays_one_without_a_connection() {
    let owner = creator(&world(), 26).await;
    let shown = async || owner.now().await["desks"][0].clone();
    assert_eq!(shown().await["owner"], json!(true));
    let start = std::time::Instant::now();
    while shown().await["up"] == json!(true) {
        assert!(start.elapsed().as_secs() < 40, "the connection stays");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(shown().await["owner"], json!(true));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn owners_change_the_registry_at_once() {
    let world = world();
    let (one, two) = (creator(&world, 23).await, creator(&world, 24).await);
    // The setup link is over for everybody, also for an owner.
    let (link, desk) = setup_link(&world);
    assert_eq!(code(add(&world, &link).await.1), "setup_over");
    one.ask(json!({"do": "backup_kept", "desk": desk})).await.unwrap();
    let again = one.ask(json!({"do": "add_desk", "code": link})).await;
    assert_eq!(code(again), "setup_over");
    let wrong = Code::OwnerBackup {
        key: new_secret(),
        desk: alan_core::desk::Desk {
            id: desk,
            address: world.desk.clone(),
        },
    };
    let (stranger, refused) = add(&world, &wrong.encode()).await;
    assert_eq!(code(refused), "not_allowed");
    assert_eq!(stranger.now().await["desks"], json!([]));

    let (_, link) = pass(&one, 4, false, "").await;
    let mut friends = Vec::new();
    for _ in 0..4 {
        let (friend, added) = add(&world, &link).await;
        added.unwrap();
        friends.push(friend);
    }
    let allow = |id: Id| json!({"do": "admin_creators", "desk": desk, "device": id, "allowed": true});
    let ban = |id: Id| json!({"do": "admin_ban", "desk": desk, "device": id, "banned": true});
    let done = tokio::join!(
        one.ask(allow(friends[0].id)),
        two.ask(allow(friends[1].id)),
        one.ask(ban(friends[2].id)),
        two.ask(ban(friends[3].id)),
    );
    for result in [done.0, done.1, done.2, done.3] {
        result.unwrap();
    }
    let all = two
        .ask(json!({"do": "admin_overview", "desk": desk}))
        .await
        .unwrap();
    for (n, friend) in friends.iter().enumerate() {
        let devices = all["devices"].as_array().unwrap();
        let shown = devices.iter().find(|d| d["id"] == json!(friend.id)).unwrap();
        assert_eq!(
            (&shown["creator"], &shown["banned"]),
            (&json!(n < 2), &json!(n > 1))
        );
    }
    room(&friends[0], "allowed").await;
    let (_, link) = pass(&one, 4, false, "").await;
    let back = friends[2].ask(json!({"do": "add_desk", "code": link})).await;
    assert_eq!(code(back), "not_let_in");
    assert_eq!(code(one.ask(ban(one.id)).await), "protected");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn a_front_desk_that_takes_no_invites() {
    let _alone = SECOND.lock().await;
    let world = second_world();
    let one = creator(&world, 25).await;
    let home = room(&one, "home").await;
    let let_in = |yes: bool| json!({"do": "desk_rules", "desk": desk_of(&one), "invites_let_in": yes});
    one.ask(let_in(false)).await.unwrap();
    until(3, "it is shown", || {
        one.state()["desks"][0]["invites_let_in"] == false
    })
    .await;
    let link = invite(&one, &home).await;
    let two = world.device(new_secret());
    let join = json!({"do": "join", "code": link});
    assert_eq!(code(two.ask(join.clone()).await), "pass_needed");
    let (_, by_pass) = pass(&one, 1, false, "").await;
    two.ask(json!({"do": "add_desk", "code": by_pass})).await.unwrap();
    two.ask(join).await.unwrap();
    one.ask(let_in(true)).await.unwrap();
    friend(&world, &invite(&one, &home).await, "Three").await;
    one.ask(json!({"do": "delete_room", "room": home})).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn a_room_comes_back_from_its_backup_code() {
    let world = world();
    let one = creator(&world, 26).await;
    let made = one
        .ask(json!({"do": "create_room", "name": "attic"}))
        .await
        .unwrap();
    let (home, backup): (Id, _) = (made["room"].as_str().unwrap().parse().unwrap(), &made["backup"]);
    let two = friend(&world, &invite(&one, &home).await, "Two").await;
    two.on().await;
    one.on().await;
    until(15, "two is listed", || listed(&one, &home) == 2).await;

    // One that the front desk has never seen, and one that was removed from the room.
    let new = world.device(new_secret());
    let restore = json!({"do": "restore_room", "code": backup});
    assert_eq!(new.ask(restore.clone()).await.unwrap()["room"], json!(home));
    let shown = new.now().await["rooms"][0].clone();
    assert_eq!(
        (&shown["name"], &shown["role"]),
        (&json!("attic"), &json!("owner"))
    );
    assert_eq!(shown["members"].as_array().unwrap().len(), 3);
    until(5, "two sees it", || listed(&two, &home) == 3).await;
    one.ask(json!({"do": "remove_member", "room": home, "device": two.id}))
        .await
        .unwrap();
    until(5, "two is out", || two.state()["rooms"][0]["dead"] == true).await;
    two.ask(restore).await.unwrap();
    until(5, "it is back", || listed(&one, &home) == 3).await;
    two.ask(json!({"do": "rules", "room": home, "name": "loft"}))
        .await
        .unwrap();
    until(5, "with the key of the room", || {
        one.state()["rooms"][0]["name"] == "loft"
    })
    .await;

    let wrong = Code::RoomBackup {
        key: new_secret(),
        desk: Code::parse(backup.as_str().unwrap()).unwrap().desk().clone(),
    };
    let nobody = world.device(new_secret());
    let refused = nobody
        .ask(json!({"do": "restore_room", "code": wrong.encode()}))
        .await;
    assert_eq!(code(refused), "not_allowed");
    assert_eq!(nobody.now().await["rooms"], json!([]));
    one.ask(json!({"do": "delete_room", "room": home})).await.unwrap();
}
