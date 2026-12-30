#![allow(dead_code)]

use std::{collections::HashMap, net::Ipv4Addr, sync::LazyLock};

use alan_core::{
    Id, RoomSecret, Secret,
    addresses::home,
    desk::Desk,
    documents::{About, FORMAT, Invite, Join, Member, Members, More, RoomDoc, Rules, Site, Who},
    envelope::{Envelope, Payload, Signed},
    rooms::Rooms,
    sealed::Kind,
};
use uuid::Uuid;

pub const NOW: u64 = 1_800_000_000;
pub const DAY: u64 = 86_400;

pub const ROOM: u8 = 0x10;
pub const INVITE: u8 = 0x20;

pub fn key(n: u8) -> Secret {
    Secret::from_bytes(&[n; 32])
}

pub fn id(n: u8) -> Id {
    static ALL: LazyLock<Vec<Id>> = LazyLock::new(|| (0..=255).map(|n| key(n).id()).collect());
    ALL[usize::from(n)]
}

/// The home address of device `n`.
pub fn ip(n: u8) -> [u8; 4] {
    static ALL: LazyLock<Vec<Ipv4Addr>> = LazyLock::new(|| (0..=255).map(|n| home(&id(n))).collect());
    ALL[usize::from(n)].octets()
}

/// Two devices with the same home address, which anybody can look for.
pub fn twins() -> [Secret; 2] {
    let mut seen: HashMap<Ipv4Addr, Secret> = HashMap::new();
    for n in 0u32.. {
        let mut bytes = [0xaa; 32];
        bytes[..4].copy_from_slice(&n.to_be_bytes());
        let new = Secret::from_bytes(&bytes);
        if let Some(old) = seen.insert(home(&new.id()), new.clone()) {
            return [old, new];
        }
    }
    unreachable!()
}

/// Always the same "random" bytes for the same number, so that the vectors stay as they are.
pub fn dice(seed: u8) -> impl FnMut(&mut [u8]) {
    let mut state = 0x9e37_79b9_7f4a_7c15 ^ u64::from(seed) << 17;
    move |to| {
        for byte in to {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *byte = (state >> 32) as u8;
        }
    }
}

/// The front desk of all rooms here.
pub fn desk() -> Desk {
    Desk {
        id: id(0x50),
        address: "https://alan.example".into(),
    }
}

/// The first secret of the room of these helpers, and later ones.
pub fn secret(n: u8) -> RoomSecret {
    RoomSecret::new(id(ROOM), [0x70 + n; 32])
}

pub fn sealed(kind: Kind, about: Option<Id>, version: u64, text: &str) -> String {
    let seed = text.bytes().fold(version as u8, u8::wrapping_add);
    secret(0)
        .seal(kind, about.as_ref(), version, &text, &mut dice(seed))
        .unwrap()
}

pub fn member_named(id: Id, name: &str) -> Member {
    Member {
        id,
        name: sealed(Kind::Name, Some(id), 1, name),
        ip_n: 0,
        lock: secret(0).lock(&id, &mut dice(id.as_bytes()[0])),
        only: None,
        machine: false,
        more: More::new(),
    }
}

/// Its name is `m` and the number.
pub fn member(n: u8) -> Member {
    static ALL: LazyLock<Vec<Member>> =
        LazyLock::new(|| (0..=255).map(|n| member_named(id(n), &format!("m{n}"))).collect());
    ALL[usize::from(n)].clone()
}

pub fn room_doc(version: u64) -> RoomDoc {
    RoomDoc {
        format: FORMAT,
        room: id(ROOM),
        version,
        created_by: id(1),
        more: More::new(),
    }
}

pub fn about(name: &str, relays: &[&str]) -> About {
    About {
        name: name.into(),
        relays: relays.iter().map(|r| r.to_string()).collect(),
        more: More::new(),
    }
}

/// Device 2 is an admin.
pub fn rules(version: u64) -> Rules {
    let about = about("treehouse", &[]);
    Rules {
        format: FORMAT,
        room: id(ROOM),
        version,
        admins: vec![id(2)],
        invite: Who::Admins,
        remove: Who::Admins,
        names_by: Who::Admins,
        about: secret(0)
            .seal(Kind::About, None, 1, &about, &mut dice(3))
            .unwrap(),
        more: More::new(),
    }
}

pub fn members(version: u64, list: &[u8]) -> Members {
    static LOCK: LazyLock<String> = LazyLock::new(|| secret(0).lock(&id(ROOM), &mut dice(4)));
    Members {
        format: FORMAT,
        room: id(ROOM),
        version,
        rules: 1,
        expires: NOW + 30 * DAY,
        secret: secret(0).id(),
        room_lock: LOCK.clone(),
        older: None,
        members: list.iter().map(|n| member(*n)).collect(),
        removed: vec![],
        closed_invites: vec![],
        sites: None,
        more: More::new(),
    }
}

/// The same list with a new secret, for all who are in it.
pub fn with_secret(mut list: Members, n: u8) -> Members {
    let new = secret(n);
    let older = [Id::from_bytes([0x70; 32])];
    list.secret = new.id();
    list.room_lock = new.lock(&id(ROOM), &mut dice(4));
    for m in &mut list.members {
        m.lock = new.lock(&m.id, &mut dice(m.id.as_bytes()[0]));
    }
    let older = new.seal(Kind::Older, None, list.version, &older, &mut dice(5));
    list.older = Some(older.unwrap());
    list
}

/// `who` is in the list, and `gone` was removed.
pub fn removed(version: u64, who: &[u8], gone: u8) -> Members {
    let mut list = members(version, who);
    list.removed = vec![id(gone)];
    with_secret(list, 1)
}

pub fn site(name: &str, device: u8) -> Site {
    let bytes = name.bytes().chain([0; 16]).take(16).collect::<Vec<_>>();
    Site {
        id: Uuid::from_slice(&bytes).unwrap(),
        name: name.into(),
        device: id(device),
        short: false,
        more: More::new(),
    }
}

pub fn sites(version: u64, all: &[Site]) -> Option<String> {
    let sealed = secret(0).seal(Kind::Sites, None, version, &all, &mut dice(6));
    Some(sealed.unwrap())
}

pub fn invite(n: u8) -> Invite {
    Invite {
        format: FORMAT,
        room: id(ROOM),
        invite: id(n),
        expires: NOW + DAY,
        secret: secret(0).id(),
        lock: secret(0).lock(&id(n), &mut dice(n)),
        label: Some(sealed(Kind::Label, Some(id(n)), 0, "for a friend")),
        more: More::new(),
    }
}

pub fn join_named(invite: Id, device: &Secret, name: &str) -> Join {
    let name = sealed(Kind::JoinName, Some(device.id()), 0, name);
    Join::new(id(ROOM), invite, device, name)
}

pub fn join(invite: u8, device: u8) -> Join {
    join_named(id(invite), &key(device), &format!("m{device}"))
}

/// Of a front desk.
pub const OWNER: u8 = 0x30;
pub const PASS: u8 = 0x31;
pub const SETUP: u8 = 0x32;

pub fn sign<T: Payload>(content: T, by: u8) -> Envelope {
    Signed::new(content, &key(by)).unwrap().into_envelope()
}

/// The room of these helpers on the device with this key, with the given member list, signed by the room key.
pub fn rooms_of(device: &Secret, list: Members) -> Rooms {
    let mut rooms = Rooms::new(device);
    rooms.add_room(id(ROOM), desk()).unwrap();
    for doc in [sign(room_doc(1), ROOM), sign(rules(1), ROOM), sign(list, ROOM)] {
        rooms.accept(&doc, NOW).unwrap();
    }
    rooms
}

pub fn rooms(me: u8, list: Members) -> Rooms {
    rooms_of(&key(me), list)
}

/// The names in a room, as this device shows them.
pub fn names(rooms: &Rooms) -> Vec<String> {
    let room = rooms.room(&id(ROOM)).unwrap();
    rooms.members(room).into_iter().map(|m| m.name).collect()
}
