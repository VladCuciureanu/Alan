#![allow(dead_code)]

use std::net::Ipv4Addr;

use alan_core::{
    Id, RootKeys, Secret,
    addresses::Address,
    documents::{Invite, Join, Member, Members, RoomDoc, Rules, Who},
    envelope::{Envelope, Payload, Signed},
    rooms::Rooms,
};

pub const NOW: u64 = 1_800_000_000;
pub const DAY: u64 = 86_400;

pub const ROOM: u8 = 0x10;
pub const INVITE: u8 = 0x20;

pub fn key(n: u8) -> Secret {
    Secret::from_bytes(&[n; 32])
}

pub fn id(n: u8) -> Id {
    key(n).id()
}

pub fn ip(n: u8) -> [u8; 4] {
    [10, 213, 77, n]
}

pub fn member(n: u8) -> Member {
    Member {
        id: id(n),
        name: format!("m{n}"),
        ip: Ipv4Addr::from(ip(n)),
        ip_sig: address(n).ip_sig,
        only: None,
        machine: false,
    }
}

pub fn room_doc(version: u64) -> RoomDoc {
    RoomDoc {
        room: id(ROOM),
        version,
        created_by: id(1),
    }
}

/// Device 2 is an admin.
pub fn rules(version: u64) -> Rules {
    Rules {
        room: id(ROOM),
        version,
        name: "treehouse".into(),
        admins: vec![id(2)],
        invite: Who::Admins,
        remove: Who::Admins,
        names_by: Who::Admins,
        relays: vec![],
    }
}

pub fn members(version: u64, list: &[u8]) -> Members {
    Members {
        room: id(ROOM),
        version,
        rules: 1,
        expires: NOW + 30 * DAY,
        members: list.iter().map(|n| member(*n)).collect(),
        removed: vec![],
        closed_invites: vec![],
        names: Default::default(),
    }
}

pub fn invite(n: u8) -> Invite {
    Invite {
        room: id(ROOM),
        invite: id(n),
        expires: NOW + DAY,
        label: "for a friend".into(),
    }
}

pub fn join(invite: u8, device: u8) -> Join {
    let name = format!("m{device}");
    Join::new(id(ROOM), id(invite), &key(device), &name, &address(device))
}

pub const ALAN: u8 = 0x30;
pub const ADDRESS: u8 = 0x31;

pub fn keys() -> RootKeys {
    RootKeys {
        alan: id(ALAN),
        address: id(ADDRESS),
    }
}

/// The address of device `n`, as the control service gives it out.
pub fn address(n: u8) -> Address {
    address_at(n, ip(n))
}

pub fn address_at(n: u8, ip: [u8; 4]) -> Address {
    Address::sign(&key(ADDRESS), &id(n), ip.into())
}

pub fn sign<T: Payload>(content: T, by: u8) -> Envelope {
    Signed::new(content, &key(by)).unwrap().into_envelope()
}

/// The room of these helpers on device `me`, with the given member list, signed by the room key.
pub fn rooms(me: u8, list: Members) -> Rooms {
    let mut rooms = Rooms::new(keys(), id(me), address(me)).unwrap();
    rooms.add_room(id(ROOM)).unwrap();
    for doc in [sign(room_doc(1), ROOM), sign(rules(1), ROOM), sign(list, ROOM)] {
        rooms.accept(&doc, NOW).unwrap();
    }
    rooms
}
