//! What the window shows, as in `DESIGN.md`, "Service pipe".

use std::collections::BTreeMap;

use alan_core::{
    Id,
    filter::Port,
    rooms::{Right, Room, Rooms},
};
use serde_json::{Value, json};

use crate::{
    book::{Book, Hosting},
    node::PeerStatus,
    relay::Home,
    util::unix_now,
};

/// What is not in the book.
#[derive(Default)]
pub struct Running {
    pub power: &'static str,
    pub problem: Option<(&'static str, String)>,
    pub relay: Option<Home>,
    pub peers: Vec<PeerStatus>,
}

/// Pings are open or closed without a word about it.
fn ports(hosting: &Hosting) -> Vec<Port> {
    hosting
        .ports
        .iter()
        .filter(|p| **p != Port::Ping)
        .copied()
        .collect()
}

pub fn state(book: Option<&Book>, running: &Running) -> Value {
    let problem = running.problem.as_ref();
    let mut state = json!({
        "power": running.power,
        "problem": problem.map(|(code, message)| json!({"code": code, "message": message})),
        "me": {"id": "", "name": "", "ip": null},
        "relay": running.relay,
        "relay_host": null,
        "lan_room": null,
        "find_lan_games": false,
        "rooms": [],
        "hosting": [],
    });
    let Some(book) = book else { return state };
    let settings = book.settings();
    let hosting = book.hosting();
    let shown = hosting.iter().filter(|h| !ports(h).is_empty());
    let shown = shown.map(|h| json!({"label": h.label, "room": h.room, "ports": ports(h)}));
    state["me"] = json!({"id": book.me, "name": settings.name, "ip": book.ip()});
    state["relay_host"] = json!(settings.relay_host);
    state["lan_room"] = json!(book.lan_room());
    state["find_lan_games"] = settings.find_lan_games.into();
    state["hosting"] = shown.collect();
    if let Some(rooms) = book.snapshot() {
        let peers: BTreeMap<Id, &PeerStatus> = running.peers.iter().map(|p| (p.id, p)).collect();
        let on = running.power == "on";
        state["rooms"] = rooms
            .rooms()
            .map(|r| room(book, &rooms, r, &peers, &hosting, on))
            .collect();
    }
    state
}

fn room(
    book: &Book,
    rooms: &Rooms,
    room: &Room,
    peers: &BTreeMap<Id, &PeerStatus>,
    hosting: &[Hosting],
    on: bool,
) -> Value {
    let id = room.id();
    let me = book.me;
    let signer = book.signer(&id).id();
    let may = |right| rooms.may(room, &signer, right) || rooms.may(room, &me, right);
    let shared = |peer: &Id| book.shared_rooms(peer).contains(&id);
    let current = rooms.members(room);

    let members = current.iter().map(|m| {
        let peer = peers.get(&m.id).filter(|_| shared(&m.id));
        let online = peer.is_some() || (m.id == me && on && room.is_on());
        json!({
            "id": m.id, "name": m.name, "ip": m.ip, "admin": m.admin,
            "owner": room.created_by() == Some(m.id), "only": m.only, "machine": m.machine, "online": online,
            "path": peer.map_or("none", |p| p.path), "rtt_ms": peer.and_then(|p| p.rtt_ms),
        })
    });

    let of_room = |h: &&Hosting| h.room == id && !ports(h).is_empty();
    let entry = |by: &Id, h: &Hosting| json!({"label": h.label, "by": by, "ports": ports(h)});
    let mut hosted: Vec<Value> = hosting.iter().filter(of_room).map(|h| entry(&me, h)).collect();
    let others = current
        .iter()
        .filter_map(|m| peers.get(&m.id))
        .filter(|p| shared(&p.id));
    hosted.extend(others.flat_map(|p| p.hosted.iter().filter(of_room).map(|h| entry(&p.id, h))));

    // An address opens in the browser with https where a web server offers it.
    let secure = |device: &Id| {
        let theirs = peers.get(device).map_or(&[][..], |p| &p.hosted);
        let list = if *device == me { hosting } else { theirs };
        list.iter()
            .any(|h| h.room == id && h.ports.contains(&Port::Tcp(443)))
    };
    let name = room.name().unwrap_or_default();
    let name_entry = |short: &str, full: String, device: &Id| json!({"name": short, "full": format!("{full}.alan"), "id": device, "https": secure(device)});
    let mut names: Vec<Value> = Vec::new();
    for (short, to) in room.names().into_iter().flatten() {
        names.push(name_entry(short, format!("{short}.{name}"), &to.id));
    }
    for (short, to) in rooms.registry().into_iter().flat_map(|r| &r.content().names) {
        if to.room == id && current.iter().any(|m| m.id == to.id) {
            names.push(name_entry(short, short.clone(), &to.id));
        }
    }

    let is_admin = current.iter().any(|m| m.id == me && m.admin);
    let mut value = json!({
        "id": id, "name": name, "on": room.is_on(), "expires": room.expires().unwrap_or(0),
        "dead": !room.is_alive(unix_now()) || book.is_closed(&id),
        "role": if signer == id { "owner" } else if is_admin { "admin" } else { "member" },
        "may": {
            "invite": may(Right::Invite), "remove": may(Right::Remove),
            "names": may(Right::Names), "rules": may(Right::Rules),
        },
        "rules": room.rules().map(|r| json!({"invite": r.invite, "remove": r.remove, "names_by": r.names_by})),
        "members": members.collect::<Vec<_>>(),
        "names": names,
        "hosted": hosted,
    });
    if may(Right::Invite) {
        let open = room
            .invites()
            .filter(|(i, join)| join.is_none() && i.content().expires > unix_now());
        let invites = open.map(|(i, _)| {
            let c = i.content();
            let mine = *i.by() == me || *i.by() == signer;
            json!({"invite": c.invite, "label": c.label, "expires": c.expires, "mine": mine})
        });
        value["invites"] = invites.collect();
    }
    value
}
