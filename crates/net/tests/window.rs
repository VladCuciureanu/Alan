//! What the window sends must be understood, and what it reads must be there.

mod common;
#[allow(dead_code)]
#[rustfmt::skip]
#[path = "../../../app/src-tauri/src/request.rs"]
mod request;

use alan_net::commands::Request;
use common::{NOWHERE, Owner, World};
use request::{Port, Proto, Request as Asked, Rules, Who};
use serde_json::{Value, json};

#[test]
fn every_request_of_the_window_is_understood() {
    let id = || "11".repeat(32);
    let uuid = || "11".repeat(16);
    let asked = [
        Asked::Hello { protocol: 2 },
        Asked::On {},
        Asked::Off {},
        Asked::SetName { name: "Zoë".into() },
        Asked::Join { code: "code".into() },
        Asked::Leave { room: id() },
        Asked::SwitchRoom { room: id(), on: true },
        Asked::LanRoom { room: None },
        Asked::LanRoom { room: Some(id()) },
        Asked::FindLanGames { on: true },
        Asked::Host {
            room: id(),
            ports: vec![Port {
                proto: Proto::Udp,
                port: 3979,
            }],
            label: "OpenTTD".into(),
        },
        Asked::Unhost { game: uuid() },
        Asked::CreateRoom {
            name: "home".into(),
            desk: None,
        },
        Asked::CreateRoom {
            name: "home".into(),
            desk: Some(id()),
        },
        Asked::ReadCode { text: "text".into() },
        Asked::AddDesk { code: "code".into() },
        Asked::RestoreRoom { code: "code".into() },
        Asked::ForgetDesk { desk: id() },
        Asked::BackupKept { desk: id() },
        Asked::MakePass {
            desk: id(),
            name: "Desk of friends".into(),
            uses: 1,
            days: 7,
            create: false,
            note: "".into(),
        },
        Asked::ClosePass {
            desk: id(),
            pass: id(),
        },
        Asked::Passes { desk: id() },
        Asked::DeskRules {
            desk: id(),
            invites_let_in: false,
        },
        Asked::Rules(Rules {
            room: id(),
            name: None,
            admins: Some(vec![id()]),
            invite: Some(Who::Members),
            remove: None,
            names_by: Some(Who::Owner),
        }),
        Asked::Invite {
            room: id(),
            label: "".into(),
            hours: 24,
        },
        Asked::CancelInvite {
            room: id(),
            invite: id(),
        },
        Asked::RemoveMember {
            room: id(),
            device: id(),
        },
        Asked::SetOnly {
            room: id(),
            device: id(),
            only: None,
        },
        Asked::SetMachine {
            room: id(),
            device: id(),
            machine: true,
        },
        Asked::SetSite {
            room: id(),
            name: "game".into(),
            device: id(),
            short: true,
        },
        Asked::RemoveSite {
            room: id(),
            site: uuid(),
        },
        Asked::DeleteRoom { room: id() },
        Asked::RelayHost {
            on: true,
            url: "http://pc.example:3340".into(),
        },
        Asked::AdminOverview { desk: id() },
        Asked::AdminCreators {
            desk: id(),
            device: id(),
            allowed: true,
        },
        Asked::AdminBan {
            desk: id(),
            device: id(),
            banned: true,
        },
    ];
    for asked in asked {
        let json = serde_json::to_value(&asked).unwrap();
        assert!(Request::parse(json.clone()).is_ok(), "{json}");
    }
}

fn keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<_> = value.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort();
    keys
}

/// The fields of `app/src/model.ts`.
#[tokio::test(flavor = "multi_thread")]
async fn the_state_has_every_field() {
    let world = World::new(NOWHERE);
    let one = world.device(alan_net::util::new_secret());
    let empty = one.ask(json!({"do": "hello", "protocol": 2})).await.unwrap();
    assert_eq!(keys(&empty), ["admin", "state", "version"]);
    // It follows from the key, so it is known before anything else.
    assert_eq!(empty["state"]["me"]["ip"], one.ip().to_string());

    let one = world.known();
    let owner = Owner::new(&one, "home", &[]);
    owner.give(&[&one]);
    one.owns(&owner.key);
    one.host(&owner.room, "game", &[alan_core::filter::Port::Udp(3979)]);
    let hello = one.ask(json!({"do": "hello", "protocol": 2})).await.unwrap();
    let state = &hello["state"];
    let all = [
        "desks",
        "event",
        "find_lan_games",
        "hosting",
        "lan_room",
        "me",
        "power",
        "problem",
        "relay",
        "relay_host",
        "rooms",
    ];
    assert_eq!(keys(state), all);
    let desk = [
        "address",
        "create",
        "id",
        "invites_let_in",
        "name",
        "owner",
        "up",
        "words",
    ];
    assert_eq!(keys(&state["desks"][0]), desk);
    assert_eq!(state["desks"][0]["name"], Value::Null);
    let room = &state["rooms"][0];
    let all = [
        "dead", "desk", "expires", "hosted", "id", "invites", "may", "members", "name", "on", "role",
        "rules", "sites",
    ];
    assert_eq!(keys(room), all);
    assert_eq!(room["role"], "owner");
    assert_eq!(
        room["may"],
        json!({"invite": true, "remove": true, "names": true, "rules": true})
    );
    assert_eq!(
        room["rules"],
        json!({"invite": "admins", "remove": "admins", "names_by": "admins"})
    );
    let member = [
        "admin", "id", "ip", "machine", "name", "online", "only", "owner", "path", "rtt_ms",
    ];
    assert_eq!(keys(&room["members"][0]), member);
    assert_eq!(room["members"][0]["owner"], true);
    let ports = json!([{"proto": "udp", "port": 3979}]);
    let id = &one.book().hosting()[0].id;
    assert_eq!(
        room["hosted"],
        json!([{"id": id, "label": "game", "by": one.id, "ports": ports}])
    );
    assert_eq!(
        state["hosting"],
        json!([{"id": id, "label": "game", "room": owner.room, "ports": ports}])
    );
}
