//! A front desk that lies, replays, withholds, swaps, says nonsense, or stops in the middle.

mod common;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use alan_core::{
    Id, Secret,
    code::{Code, InviteCode, PassCode},
    desk::{Desk, hello},
    documents::{Members, Registry},
    envelope::{Envelope, Signed},
};
use alan_net::util::{fill, new_secret, unix_now};
use common::{Device, Owner, World, connected, until};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::broadcast,
};
use tokio_websockets::{Message, ServerBuilder};

enum Reply {
    /// The fields next to `n` and `ok`.
    Fine(Value),
    Refused(Value),
    Raw(Message),
    /// Does what is asked, and ends the connection instead of saying so.
    DoAndCut,
    Cut,
}

type Lie = Box<dyn FnMut(&Value) -> Option<Reply> + Send>;
type Edit = Box<dyn Fn(&mut Value) + Send>;

#[derive(Default)]
struct Mind {
    /// What it says about each room.
    rooms: HashMap<Id, Vec<Envelope>>,
    asked: Vec<Value>,
    connections: usize,
    lie: Option<Lie>,
    /// Changes its first message.
    first: Option<Edit>,
    registry: Option<Value>,
}

struct Liar {
    key: Secret,
    desk: Desk,
    mind: Arc<Mutex<Mind>>,
    news: broadcast::Sender<Message>,
}

impl Liar {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let key = new_secret();
        let mind = Arc::new(Mutex::new(Mind::default()));
        let (news, _) = broadcast::channel(100);
        let (of_task, says, signer) = (mind.clone(), news.clone(), key.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, of_task.clone(), says.subscribe(), signer.clone()));
            }
        });
        let desk = Desk {
            id: key.id(),
            address,
        };
        Liar {
            key,
            desk,
            mind,
            news,
        }
    }

    fn world(&self) -> World {
        World::new(&self.desk.address)
    }

    fn device(&self, world: &World) -> Device {
        let device = world.device(new_secret());
        device.book().registered(&self.desk).unwrap();
        device
    }

    fn mind<T>(&self, change: impl FnOnce(&mut Mind) -> T) -> T {
        change(&mut self.mind.lock().unwrap())
    }

    fn keeps(&self, owner: &Owner) {
        self.mind(|m| m.rooms.insert(owner.room, owner.documents()));
    }

    fn lies(&self, lie: impl FnMut(&Value) -> Option<Reply> + Send + 'static) {
        self.mind(|m| m.lie = Some(Box::new(lie)));
    }

    fn asked(&self, what: &str) -> usize {
        self.mind(|m| m.asked.iter().filter(|a| a["do"] == what).count())
    }

    fn says(&self, news: Value) {
        self.news.send(Message::text(news.to_string())).unwrap();
    }

    /// Everything that was said before has been heard.
    async fn heard(&self, by: &Device, room: &Id) {
        let old = by.book().is_closed(room);
        self.says(json!({"kind": "closed", "room": room}));
        until(3, "the news are heard", || by.book().is_closed(room)).await;
        by.book().set_closed(&self.desk.id, *room, old);
    }
}

async fn serve(
    stream: TcpStream,
    mind: Arc<Mutex<Mind>>,
    mut news: broadcast::Receiver<Message>,
    key: Secret,
) -> Option<()> {
    let (request, mut socket) = ServerBuilder::new().accept(stream).await.ok()?;
    let header = |name: &str| request.headers().get(name)?.to_str().ok();
    let device: Id = header("alan-id")?.parse().ok()?;
    let nonce = data_encoding::HEXLOWER.decode(header("alan-nonce")?.as_bytes());
    let sig = hello(&key, &device, &nonce.ok()?.try_into().ok()?);
    let mut first =
        json!({"kind": "hello", "format": 3, "desk": key.id(), "sig": sig, "create": true, "owner": false});
    {
        let mut mind = mind.lock().unwrap();
        mind.connections += 1;
        mind.first.iter().for_each(|change| change(&mut first));
    }
    socket.send(Message::text(first.to_string())).await.ok()?;
    loop {
        let message = tokio::select! {
            message = socket.next() => message?.ok()?,
            Ok(new) = news.recv() => {
                socket.send(new).await.ok()?;
                continue;
            }
        };
        let Some(Ok(ask)) = message.as_text().map(serde_json::from_str::<Value>) else {
            continue;
        };
        let reply = {
            let mut mind = mind.lock().unwrap();
            mind.asked.push(ask.clone());
            let lie = mind.lie.as_mut().and_then(|lie| lie(&ask));
            match lie {
                None => Reply::Fine(honest(&mut mind, &ask)),
                Some(Reply::DoAndCut) => {
                    honest(&mut mind, &ask);
                    Reply::Cut
                }
                Some(lie) => lie,
            }
        };
        let with = |mut fields: Value, ok: bool| {
            fields["n"] = ask["n"].clone();
            fields["ok"] = ok.into();
            Message::text(fields.to_string())
        };
        let answer = match reply {
            Reply::Fine(fields) => with(fields, true),
            Reply::Refused(fields) => with(fields, false),
            Reply::Raw(message) => message,
            Reply::Cut | Reply::DoAndCut => return None,
        };
        socket.send(answer).await.ok()?;
    }
}

fn honest(mind: &mut Mind, ask: &Value) -> Value {
    match ask["do"].as_str().unwrap() {
        "rooms" => {
            let have = ask["have"].as_object().unwrap();
            let docs = |id: &String| mind.rooms.get(&id.parse().unwrap()).cloned().unwrap_or_default();
            let rooms = have
                .keys()
                .map(|id| (id.clone(), json!({"docs": docs(id), "open": true})));
            json!({"rooms": rooms.collect::<serde_json::Map<_, _>>()})
        }
        "put" => {
            let doc: Envelope = serde_json::from_value(ask["doc"].clone()).unwrap();
            for docs in mind.rooms.values_mut() {
                docs.iter_mut()
                    .filter(|d| d.kind == doc.kind)
                    .for_each(|d| *d = doc.clone());
            }
            json!({})
        }
        "setup" => {
            mind.registry = Some(ask["registry"].clone());
            json!({"create": true, "owner": true, "invites_let_in": true})
        }
        "set_registry" => {
            mind.registry = Some(ask["doc"].clone());
            json!({})
        }
        "registry" => json!({"doc": mind.registry}),
        _ => json!({}),
    }
}

fn problem(device: &Device) -> Value {
    device.state()["problem"]["code"].clone()
}

fn version(device: &Device, room: &Id) -> u64 {
    device.book().with_room(room, |_, r| r.versions()[2]).unwrap()
}

fn shown_names(device: &Device) -> Vec<String> {
    let state = device.state();
    let members = state["rooms"][0]["members"].as_array().unwrap();
    members
        .iter()
        .map(|m| m["name"].as_str().unwrap().into())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn one_with_another_key_is_told_nothing() {
    let (liar, world) = (Liar::start().await, World::new(common::NOWHERE));
    let one = world.device(new_secret());
    // At the address of the one that the invite named.
    let desk = Desk {
        id: new_secret().id(),
        address: liar.desk.address.clone(),
    };
    one.book().registered(&desk).unwrap();
    let owner = Owner::at(desk, &one, "room", &[]);
    owner.give(&[&one]);
    one.ask(json!({"do": "on"})).await.unwrap();
    until(5, "it is said", || problem(&one) == "desk_changed").await;
    let failed = one
        .ask(json!({"do": "rules", "room": owner.room, "name": "x"}))
        .await;
    assert_eq!(failed.unwrap_err().code, "not_allowed");
    one.owns(&owner.key);
    let failed = one
        .ask(json!({"do": "invite", "room": owner.room, "label": "", "hours": 1}))
        .await;
    assert_eq!(failed.unwrap_err().code, "desk_changed");
    // It names the right key, but cannot sign with it.
    let (real, shown) = (owner.desk.id, liar.mind(|m| m.connections));
    liar.mind(|m| m.first = Some(Box::new(move |first| first["desk"] = json!(real))));
    let failed = one
        .ask(json!({"do": "invite", "room": owner.room, "label": "", "hours": 1}))
        .await;
    assert_eq!(failed.unwrap_err().code, "desk_changed");
    assert!(liar.mind(|m| m.connections) > shown);
    assert_eq!(liar.mind(|m| m.asked.len()), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn another_format_is_said() {
    for (format, expected) in [(4, "update_needed"), (2, "older_desk")] {
        let liar = Liar::start().await;
        let one = liar.device(&liar.world());
        Owner::at(liar.desk.clone(), &one, "room", &[]).give(&[&one]);
        liar.mind(|m| m.first = Some(Box::new(move |first| first["format"] = format.into())));
        one.ask(json!({"do": "on"})).await.unwrap();
        until(5, expected, || problem(&one) == expected).await;
        assert_eq!(liar.mind(|m| m.asked.len()), 0);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn three_rooms_are_one_question() {
    let liar = Liar::start().await;
    let world = liar.world();
    let one = liar.device(&world);
    for name in ["first", "second", "third"] {
        let owner = Owner::at(liar.desk.clone(), &one, name, &[]);
        owner.give(&[&one]);
        liar.keeps(&owner);
    }
    one.on().await;
    until(5, "asked", || liar.asked("rooms") == 1).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(liar.mind(|m| (m.connections, m.asked.len())), (1, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn old_swapped_and_forged_documents_change_nothing() {
    let liar = Liar::start().await;
    let world = liar.world();
    let [one, two, three] = [(); 3].map(|()| liar.device(&world));
    let mut owner = Owner::at(liar.desk.clone(), &one, "room", &[&two, &three]);
    let old = owner.documents();
    let removal = owner
        .rooms
        .remove(&owner.room, &owner.key, &three.id, unix_now(), &mut fill);
    removal.unwrap().iter().for_each(|d| owner.take(d));
    owner.give(&[&one]);
    liar.keeps(&owner);
    one.on().await;
    until(5, "asked", || liar.asked("rooms") == 1).await;
    let (before, names) = (version(&one, &owner.room), shown_names(&one));
    assert_eq!(names.len(), 2);

    let list = owner
        .documents()
        .into_iter()
        .find(|d| d.kind == "members")
        .unwrap();
    let content = list.open_as::<Members>().unwrap().content().clone();
    let swapped = |content: &Members| {
        let mut content = content.clone();
        content.version += 1;
        let (a, b) = (content.members[0].name.clone(), content.members[1].name.clone());
        (content.members[0].name, content.members[1].name) = (b, a);
        content
    };
    let altered = Envelope {
        payload: data_encoding::BASE64.encode(&serde_json::to_vec(&swapped(&content)).unwrap()),
        ..list.clone()
    };
    let forged = |key: &Secret| Signed::new(swapped(&content), key).unwrap().into_envelope();
    let mut bad = vec![altered, forged(&liar.key), forged(&new_secret())];
    // The old list, in which the removed one still is.
    bad.extend(old);
    // Of another room, which the same front desk keeps.
    bad.extend(Owner::at(liar.desk.clone(), &two, "other", &[&three]).documents());
    for doc in &bad {
        liar.says(json!({"kind": "doc", "room": owner.room, "doc": doc}));
    }
    // And as an answer.
    let room = owner.room;
    let answer = json!({"rooms": {room.to_string(): {"docs": bad, "open": true}}});
    liar.lies(move |ask| (ask["do"] == "rooms").then(|| Reply::Fine(answer.clone())));

    for nonsense in [
        json!({"kind": "doc", "room": room}),
        json!({"kind": "doc", "room": room, "doc": {"type": "members", "payload": "%", "by": "", "sig": ""}}),
        json!({"kind": "online", "room": room, "at": 5}),
        json!({"kind": "online", "room": room, "at": {three.id.to_string(): "nonsense"}}),
        json!({"kind": "party", "room": room}),
        json!({"n": 999, "ok": true}),
        json!([1]),
        json!(null),
    ] {
        liar.says(nonsense);
    }
    for raw in [
        Message::text("{"),
        Message::binary(vec![0xff; 100]),
        Message::text(""),
    ] {
        liar.news.send(raw).unwrap();
    }
    liar.heard(&one, &room).await;
    assert_eq!((version(&one, &room), shown_names(&one)), (before, names));
    assert!(!one.book().permits(&three.id));
    assert_eq!(liar.mind(|m| m.connections), 1, "the connection has survived it");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_it_withholds_comes_from_friends() {
    let liar = Liar::start().await;
    let world = liar.world();
    let [one, two, three] = [(); 3].map(|()| liar.device(&world));
    let mut owner = Owner::at(liar.desk.clone(), &one, "room", &[&two, &three]);
    owner.give(&[&one, &two, &three]);
    for device in [&one, &two, &three] {
        device.on().await;
    }
    connected(&[&one, &two, &three]).await;
    // It says that the room is gone, and that nobody is there. The friends stay together.
    liar.says(json!({"kind": "closed", "room": owner.room}));
    liar.says(json!({"kind": "online", "room": owner.room, "at": {}}));
    until(3, "heard", || one.book().is_closed(&owner.room)).await;
    assert!(one.sees(&two));

    // It tells nobody of a removal.
    let removal = owner
        .rooms
        .remove(&owner.room, &owner.key, &three.id, unix_now(), &mut fill);
    let removal = removal.unwrap();
    removal.iter().for_each(|d| owner.take(d));
    two.accept(&removal);
    until(3, "one has it from two", || !one.book().permits(&three.id)).await;
    until(3, "three is cut off", || !one.sees(&three) && !two.sees(&three)).await;
    assert!(one.sees(&two));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_survives_a_cut_connection() {
    let liar = Liar::start().await;
    let world = liar.world();
    let one = liar.device(&world);
    let owner = Owner::at(liar.desk.clone(), &one, "room", &[]);
    owner.give(&[&one]);
    one.owns(&owner.key);
    liar.keeps(&owner);
    one.on().await;
    let rename = |name: &str| one.ask(json!({"do": "rules", "room": owner.room, "name": name}));
    let shown = || one.state()["rooms"][0]["name"].clone();

    // Before it is stored, and after.
    for (name, reply) in [
        ("before", (|| Reply::Cut) as fn() -> Reply),
        ("after", || Reply::DoAndCut),
    ] {
        let mut once = Some(reply);
        liar.lies(move |ask| (ask["do"] == "put").then(|| once.take())?.map(|reply| reply()));
        assert_eq!(rename(name).await.unwrap_err().code, "desk_down");
        if name == "after" {
            until(5, "it was stored, and is here after all", || shown() == name).await;
        }
        rename(name).await.unwrap();
        until(3, "renamed", || shown() == name).await;
    }

    // While it answers what is new.
    let before = liar.asked("rooms");
    let mut left = 2;
    liar.lies(move |ask| {
        let cut = ask["do"] == "rooms" && left > 0;
        left -= i32::from(cut);
        cut.then_some(Reply::Cut)
    });
    assert_eq!(rename("last").await.unwrap_err().code, "desk_down");
    until(10, "it is back by itself", || liar.asked("rooms") >= before + 3).await;
    rename("last").await.unwrap();
    until(3, "renamed", || shown() == "last").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_of_the_wrong_kind_or_size() {
    let liar = Liar::start().await;
    let world = liar.world();
    let one = liar.device(&world);
    let owner = Owner::at(liar.desk.clone(), &one, "room", &[]);
    owner.give(&[&one]);
    one.owns(&owner.key);
    liar.keeps(&owner);
    let room = owner.room.to_string();
    let rename = || one.ask(json!({"do": "rules", "room": room, "name": "new"}));
    type Case = (fn() -> Reply, &'static str);
    let wrong: [Case; 6] = [
        (|| Reply::Fine(json!({})), "desk_down"),
        (|| Reply::Fine(json!({"rooms": 5})), "desk_down"),
        (|| Reply::Refused(json!({})), "desk_down"),
        (
            || Reply::Refused(json!({"error": "limit", "message": "a\u{1b}b"})),
            "limit",
        ),
        (|| Reply::Raw(Message::text("x".repeat(33 << 20))), "desk_down"),
        (|| Reply::Raw(Message::close(None, "")), "desk_down"),
    ];
    for (reply, expected) in wrong {
        liar.lies(move |ask| (ask["do"] == "rooms").then(reply));
        let failed = rename().await.unwrap_err();
        assert_eq!(failed.code, expected, "{failed}");
        assert!(!failed.message.contains('\u{1b}'));
    }
    liar.lies(|_| None);
    rename().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invite_is_not_taken_from_a_liar() {
    let liar = Liar::start().await;
    let world = liar.world();
    let [one, two] = [(); 2].map(|()| liar.device(&world));
    let mut owner = Owner::at(liar.desk.clone(), &one, "room", &[]);
    let mut invite = |key: Secret| {
        let new = owner
            .rooms
            .invite(&owner.room, &owner.key, key, "", 3600, unix_now(), &mut fill);
        let (invite, code) = new.unwrap();
        owner.take(&invite);
        (invite, code)
    };
    let (good, code) = invite(new_secret());
    let (other, _) = invite(new_secret());
    // Signed by the front desk instead of somebody from the room, with a secret that it knows.
    let content = good
        .open_as::<alan_core::documents::Invite>()
        .unwrap()
        .content()
        .clone();
    let forged = Signed::new(content, &liar.key).unwrap().into_envelope();
    let join = |code: &InviteCode| two.ask(json!({"do": "join", "code": code.link()}));
    let documents = owner.documents();
    for lie in [
        json!({}),
        json!({"doc": 1}),
        json!({"doc": other}),
        json!({"docs": []}),
        json!({"docs": documents}),
        json!({"doc": forged}),
    ] {
        let shown = lie.to_string();
        let answer = json!({"docs": documents});
        liar.lies(move |ask| match ask["do"].as_str() {
            Some("invite") => Some(Reply::Fine(lie.clone())),
            Some("join") => Some(Reply::Fine(answer.clone())),
            _ => None,
        });
        assert!(join(&code).await.is_err(), "{shown}");
        assert!(two.book().room_ids().is_empty(), "{shown}");
    }

    // Another front desk than the link says, and an address that leads nowhere good.
    let wrong = |id, address: &str| InviteCode {
        desk: Desk {
            id,
            address: address.into(),
        },
        ..code.clone()
    };
    let failed = join(&wrong(new_secret().id(), &liar.desk.address)).await;
    assert_eq!(failed.unwrap_err().code, "desk_changed");
    let one = World::new("https://desk.example").device(new_secret());
    let failed = one.ask(json!({"do": "join", "code": code.link()})).await;
    assert_eq!(failed.unwrap_err().code, "bad_desk");

    // A known room stays where it is, whatever a later link says.
    owner.give(&[&two]);
    let failed = join(&wrong(new_secret().id(), "https://desk.example")).await;
    assert_eq!(failed.unwrap_err().code, "other_desk");
    assert_eq!(two.book().desks(), std::slice::from_ref(&liar.desk));
}

/// Whoever has the setup link, at a front desk that Alan does not know yet.
fn setup(liar: &Liar) -> Value {
    let (key, desk) = (new_secret(), liar.desk.clone());
    json!({"do": "add_desk", "code": Code::Setup { key, desk }.link()})
}

fn no() -> Option<Reply> {
    Some(Reply::Refused(json!({"error": "not_allowed", "message": "no"})))
}

#[tokio::test(flavor = "multi_thread")]
async fn setting_up_survives_a_lost_answer() {
    let liar = Liar::start().await;
    let one = liar.world().device(new_secret());
    let mut first = true;
    liar.lies(move |ask| {
        let cut = ask["do"] == "setup" && std::mem::take(&mut first);
        cut.then_some(Reply::DoAndCut)
    });
    let asked = setup(&liar);
    assert_eq!(one.ask(asked.clone()).await.unwrap_err().code, "desk_down");
    assert_eq!(one.now().await["desks"], json!([]));
    let added = one.ask(asked.clone()).await.unwrap();
    // The key that the front desk has got, and its backup code, which nobody has seen before.
    assert_eq!(liar.asked("setup"), 1);
    let Ok(Code::OwnerBackup { key, desk }) = Code::parse(added["backup"].as_str().unwrap()) else {
        panic!()
    };
    assert_eq!(desk, liar.desk);
    let registry: Envelope = serde_json::from_value(liar.mind(|m| m.registry.clone()).unwrap()).unwrap();
    let registry = registry.open_as::<Registry>().unwrap();
    assert_eq!(*registry.by(), key.id());
    assert_eq!(registry.content().owners, [one.id]);
    // Until the user has kept it, the same link shows it again, but no other key does.
    let again = one.ask(asked.clone()).await.unwrap();
    assert_eq!(again["backup"], added["backup"]);
    let other = Code::Setup {
        key: new_secret(),
        desk: liar.desk.clone(),
    };
    let guessed = json!({"do": "add_desk", "code": other.link()});
    assert_eq!(one.ask(guessed).await.unwrap_err().code, "setup_over");
    let kept = json!({"do": "backup_kept", "desk": liar.desk.id});
    one.ask(kept).await.unwrap();
    assert_eq!(one.ask(asked).await.unwrap_err().code, "setup_over");
    // The words of a front desk that is known here do not make another address right.
    let elsewhere = Desk {
        address: "https://desk.example".into(),
        ..liar.desk.clone()
    };
    let (key, name) = (new_secret(), "A desk".into());
    let moved = Code::Pass(PassCode {
        key,
        name,
        desk: elsewhere,
    });
    let moved = json!({"do": "add_desk", "code": moved.link()});
    assert_eq!(one.ask(moved).await.unwrap_err().code, "other_address");
    // The backup code makes another device an owner as well.
    let two = liar.world().device(new_secret());
    two.ask(json!({"do": "add_desk", "code": added["backup"]}))
        .await
        .unwrap();
    let hello = two.ask(json!({"do": "hello", "protocol": 2})).await.unwrap();
    assert_eq!(hello["admin"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_setup_or_pass_leaves_nothing() {
    let liar = Liar::start().await;
    let one = liar.world().device(new_secret());
    liar.lies(|ask| (ask["do"] == "setup" || ask["do"] == "use_pass").then(no)?);
    assert_eq!(one.ask(setup(&liar)).await.unwrap_err().code, "setup_over");
    assert!(!one.book().vault.has_owner_key(&liar.desk.id).unwrap());
    let pass = |desk| {
        let (key, name) = (new_secret(), "A desk".into());
        json!({"do": "add_desk", "code": Code::Pass(PassCode { key, name, desk }).link()})
    };
    let refused = one.ask(pass(liar.desk.clone())).await.unwrap_err();
    assert_eq!(refused.code, "not_let_in");
    assert_eq!(one.now().await["desks"], json!([]));
    // One that names another front desk at this address.
    let other = Desk {
        id: new_secret().id(),
        ..liar.desk.clone()
    };
    let asked = liar.mind(|m| m.asked.len());
    assert_eq!(one.ask(pass(other)).await.unwrap_err().code, "desk_changed");
    assert_eq!(liar.mind(|m| m.asked.len()), asked);
    let room = Owner::at(liar.desk.clone(), &one, "room", &[]).key;
    let backup = Code::RoomBackup {
        key: room,
        desk: liar.desk.clone(),
    };
    let wrong = one.ask(json!({"do": "add_desk", "code": backup.encode()})).await;
    assert_eq!(wrong.unwrap_err().code, "bad_request");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_signs_nothing_that_a_liar_made() {
    let liar = Liar::start().await;
    let one = liar.world().device(new_secret());
    one.ask(setup(&liar)).await.unwrap();
    let desk = liar.desk.id;
    let ban = |n| {
        let device = Secret::from_bytes(&[n; 32]).id();
        one.ask(json!({"do": "admin_ban", "desk": desk, "device": device, "banned": true}))
    };
    let first = liar.mind(|m| m.registry.clone()).unwrap();
    ban(1).await.unwrap();
    ban(2).await.unwrap();
    // The first one again, which would take back both.
    let last = liar.mind(|m| m.registry.replace(first.clone())).unwrap();
    assert_eq!(ban(3).await.unwrap_err().code, "older");
    // One with the liar as its owner.
    let content = serde_json::from_value::<Envelope>(first).unwrap();
    let mut content = content.open_as::<Registry>().unwrap().content().clone();
    content.owners.push(new_secret().id());
    let forged = Signed::new(content, &liar.key).unwrap().into_envelope();
    liar.mind(|m| m.registry = Some(json!(forged)));
    assert_eq!(ban(3).await.unwrap_err().code, "wrong_signer");
    liar.mind(|m| m.registry = Some(last));
    ban(3).await.unwrap();

    let forget = || one.ask(json!({"do": "forget_desk", "desk": desk}));
    assert_eq!(forget().await.unwrap_err().code, "only_owner");
    let registry = liar.mind(|m| m.registry.clone()).unwrap();
    let registry: Envelope = serde_json::from_value(registry).unwrap();
    assert_eq!(registry.open_as::<Registry>().unwrap().content().banned.len(), 3);

    // What it says about passes is only shown, and a note is not among it.
    let pass = new_secret().id();
    let listed = json!({"pass": pass, "uses": 1, "used": 9, "expires": 1, "create": false, "note": "x"});
    liar.lies(move |ask| (ask["do"] == "passes").then(|| Reply::Fine(json!({"passes": [listed]}))));
    let shown = one.ask(json!({"do": "passes", "desk": desk})).await.unwrap();
    assert_eq!(shown["passes"][0]["note"], "");
    // It cannot stop anybody from leaving it by claiming another key.
    liar.lies(|_| None);
    one.daemon
        .keeper()
        .unwrap()
        .line(&liar.desk)
        .unwrap()
        .close()
        .await;
    liar.mind(|m| m.first = Some(Box::new(|first| first["desk"] = json!(new_secret().id()))));
    forget().await.unwrap();
    assert_eq!(one.now().await["desks"], json!([]));
    assert!(!one.book().vault.has_owner_key(&desk).unwrap());
}

/// A backup code of a room, and a front desk that has nothing good to say about the room.
#[tokio::test(flavor = "multi_thread")]
async fn a_room_is_not_restored_from_a_liar() {
    let liar = Liar::start().await;
    let world = liar.world();
    let [one, two] = [(); 2].map(|()| liar.device(&world));
    let owner = Owner::at(liar.desk.clone(), &one, "room", &[]);
    let other = Owner::at(liar.desk.clone(), &one, "other", &[]);
    let (key, desk) = (owner.key.clone(), liar.desk.clone());
    let restore = json!({"do": "restore_room", "code": Code::RoomBackup { key, desk }.encode()});
    let mut forged = owner.documents();
    forged[2].by = liar.key.id().to_string();
    for docs in [json!(null), json!([]), json!(other.documents()), json!(forged)] {
        let shown = docs.to_string();
        liar.lies(move |ask| (ask["do"] == "restore").then(|| Reply::Fine(json!({"docs": docs}))));
        assert!(two.ask(restore.clone()).await.is_err(), "{shown}");
        assert!(two.book().room_ids().is_empty() && !two.book().owns(&owner.room));
    }
    let docs = owner.documents();
    liar.lies(move |ask| (ask["do"] == "restore").then(|| Reply::Fine(json!({"docs": docs}))));
    two.ask(restore).await.unwrap();
    assert_eq!(two.now().await["rooms"][0]["name"], "room");
    assert!(two.book().owns(&owner.room));
}

#[tokio::test(flavor = "multi_thread")]
async fn alan_is_idle_without_a_front_desk() {
    let one = World::new(common::NOWHERE).device(new_secret());
    one.on().await;
    assert_eq!(one.now().await["desks"], json!([]));
    let asked = one.ask(json!({"do": "create_room", "name": "home"})).await;
    assert_eq!(asked.unwrap_err().code, "not_allowed");
    for (text, expected) in [("", "bad_code"), ("https://desk.example/i#", "bad_code")] {
        let read = one.ask(json!({"do": "read_code", "text": text})).await;
        assert_eq!(read.unwrap_err().code, expected);
    }
    let unknown = json!({"do": "forget_desk", "desk": new_secret().id()});
    assert_eq!(one.ask(unknown).await.unwrap_err().code, "not_found");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_of_several_front_desks_has_to_be_named() {
    let (first, second) = (Liar::start().await, Liar::start().await);
    let one = first.device(&first.world());
    one.book().registered(&second.desk).unwrap();
    let asked = json!({"do": "create_room", "name": "home"});
    assert_eq!(one.ask(asked.clone()).await.unwrap_err().code, "which_desk");
    let there = json!({"do": "create_room", "name": "home", "desk": second.desk.id});
    one.ask(there).await.unwrap();
    assert_eq!(one.now().await["rooms"][0]["desk"], json!(second.desk.id));
    // While only one of them allows it, no question arises.
    first.mind(|m| m.first = Some(Box::new(|first| first["create"] = false.into())));
    one.daemon
        .keeper()
        .unwrap()
        .line(&first.desk)
        .unwrap()
        .close()
        .await;
    one.ask(asked).await.unwrap();
}

/// The answer to the setup got lost, and then Alan ended.
#[tokio::test(flavor = "multi_thread")]
async fn setting_up_survives_a_restart() {
    let liar = Liar::start().await;
    let world = liar.world();
    let one = world.device(new_secret());
    liar.lies(|ask| (ask["do"] == "setup").then_some(Reply::DoAndCut));
    let asked = setup(&liar);
    assert_eq!(one.ask(asked.clone()).await.unwrap_err().code, "desk_down");
    let copy = tempfile::tempdir().unwrap();
    for file in std::fs::read_dir(one.folder.path()).unwrap() {
        let file = file.unwrap();
        if file.file_name() != "lock" {
            std::fs::copy(file.path(), copy.path().join(file.file_name())).unwrap();
        }
    }
    let again = world.device_in(copy, one.book().device().clone());
    let added = again.ask(asked).await.unwrap();
    assert_eq!(added["desk"], json!(liar.desk.id));
    let backup = Code::parse(added["backup"].as_str().unwrap()).unwrap();
    assert!(matches!(backup, Code::OwnerBackup { desk, .. } if desk == liar.desk));
    assert_eq!(liar.asked("setup"), 1);
    assert_eq!(again.now().await["desks"][0]["id"], json!(liar.desk.id));
}
