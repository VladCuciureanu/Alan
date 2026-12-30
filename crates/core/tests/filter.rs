//! "We" are member 1; member 2 is the peer in most tests. The LAN room is `ROOM`.

mod common;

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use alan_core::{
    Id, Refused,
    filter::{ANNOUNCEMENTS, Drop, Filter, Hosted, MAX_HOSTED, Moment, NEVER_OPEN, Port, Target},
    rooms::{Access, PeerAccess},
};
use common::*;
use etherparse::PacketBuilder;

const EVERYONE: [u8; 4] = [255; 4];
const SUBNET: [u8; 4] = [10, 213, 255, 255];
const MINECRAFT: [u8; 4] = [224, 0, 2, 60];
const NAME_SERVER: [u8; 4] = [10, 213, 0, 53];
const OTHER: u8 = 0x11;

struct Test {
    filter: Filter,
    start: Instant,
    now: Instant,
}

impl Test {
    /// Members 2 and 3 are in the room, and the ports are open there.
    fn new(open: &[Port]) -> Self {
        let now = Instant::now();
        let mut t = Test {
            filter: Filter::new(),
            start: now,
            now,
        };
        t.allow(&[(2, &[ROOM]), (3, &[ROOM])]);
        t.host(ROOM, open);
        t.filter.set_lan_room(Some(id(ROOM)));
        t
    }
    fn moment(&self) -> Moment {
        Moment {
            unix: NOW + (self.now - self.start).as_secs(),
            instant: self.now,
        }
    }
    fn allow(&mut self, peers: &[(u8, &[u8])]) {
        let peers = peers
            .iter()
            .map(|(n, rooms)| (*n, ip(*n), *rooms))
            .collect::<Vec<_>>();
        self.allow_at(&peers);
    }
    fn allow_at(&mut self, peers: &[(u8, [u8; 4], &[u8])]) {
        let peer = |(n, ip, rooms): &(u8, [u8; 4], &[u8])| {
            let rooms: BTreeMap<Id, u64> = rooms.iter().map(|r| (id(*r), NOW + 30 * DAY)).collect();
            let ip = (*ip).into();
            (id(*n), PeerAccess { ip, rooms })
        };
        let access = Access {
            me: id(1),
            ip: ip(1).into(),
            peers: peers.iter().map(peer).collect(),
        };
        self.filter.set_access(&access, self.moment());
    }
    fn host(&mut self, room: u8, ports: &[Port]) {
        let hosted: Vec<_> = ports.iter().map(|p| hosted(room, *p)).collect();
        self.filter.set_hosted(&hosted, self.moment()).unwrap();
    }
    fn wait(&mut self, seconds: u64) {
        self.now += Duration::from_secs(seconds);
    }
    fn send(&mut self, packet: &[u8]) -> Result<Target, Drop> {
        self.filter.outbound(packet, self.now)
    }
    /// What gets on the way to the target.
    fn leave(&mut self, packet: &[u8]) -> Result<(Target, Vec<u8>), Drop> {
        let mut packet = packet.to_vec();
        let target = self.filter.leave(&mut packet, self.now)?;
        Ok((target, packet))
    }
    /// What gets to our system.
    fn enter(&mut self, from: u8, packet: &[u8]) -> Result<Vec<u8>, Drop> {
        let mut packet = packet.to_vec();
        self.filter.enter(&id(from), &mut packet, self.now)?;
        Ok(packet)
    }
    fn receive(&mut self, from: u8, packet: &[u8]) -> Result<(), Drop> {
        self.filter.inbound(&id(from), packet, self.now)
    }
}

fn hosted(room: u8, port: Port) -> Hosted {
    Hosted {
        room: id(room),
        port,
        expires: None,
    }
}

fn udp(from: [u8; 4], from_port: u16, to: [u8; 4], to_port: u16, size: usize) -> Vec<u8> {
    let mut packet = Vec::new();
    PacketBuilder::ipv4(from, to, 64)
        .udp(from_port, to_port)
        .write(&mut packet, &vec![0x5a; size])
        .unwrap();
    packet
}

fn tcp(from: [u8; 4], from_port: u16, to: [u8; 4], to_port: u16, flags: &str) -> Vec<u8> {
    let mut b = PacketBuilder::ipv4(from, to, 64).tcp(from_port, to_port, 1, 1000);
    for flag in flags.chars() {
        b = match flag {
            's' => b.syn(),
            'a' => b.ack(1),
            'f' => b.fin(),
            'r' => b.rst(),
            _ => unreachable!(),
        };
    }
    let mut packet = Vec::new();
    b.write(&mut packet, b"data").unwrap();
    packet
}

fn ping(from: [u8; 4], to: [u8; 4], id: u16, reply: bool) -> Vec<u8> {
    let b = PacketBuilder::ipv4(from, to, 64);
    let b = if reply {
        b.icmpv4_echo_reply(id, 1)
    } else {
        b.icmpv4_echo_request(id, 1)
    };
    let mut packet = Vec::new();
    b.write(&mut packet, b"data").unwrap();
    packet
}

/// Everything that can make the filter let answers in, and why it may. A row that is added to the filter without one
/// here is a mistake.
#[test]
fn every_way_that_we_open_for_others() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum OurPort {
        /// Never hosted: a program of the user's.
        Client,
        /// Hosted for a room that the other one is not in.
        Server,
        /// The same, but no longer hosted while the server goes on.
        ClosedServer,
    }
    use OurPort::*;
    const P: u16 = 4000;
    const Q: u16 = 7000;
    let (us, them) = (ip(1), ip(2));
    let out = |flags| tcp(us, P, them, Q, flags);
    let back = |flags| tcp(them, Q, us, P, flags);
    // (what we send, what comes back, whether it opens a way from a client's port, why)
    let ways = [
        (out("s"), back("sa"), true, "the user's program connects to them"),
        (out("s"), back("a"), true, "the same connection, later"),
        (
            out("s"),
            back("s"),
            false,
            "a lone SYN is no answer, but a connection of theirs",
        ),
        (out("sa"), back("a"), false, "accepting is not connecting"),
        (out("a"), back("a"), false, "no SYN of ours was seen"),
        (out("r"), back("a"), false, "a refusal opens nothing"),
        (
            udp(us, P, them, Q, 9),
            udp(them, Q, us, P, 9),
            true,
            "the user's program asks them",
        ),
        (
            udp(us, P, them, Q, 9),
            udp(them, Q + 1, us, P, 9),
            false,
            "another port of theirs was not asked",
        ),
        (
            udp(us, P, EVERYONE, Q, 9),
            udp(them, Q, us, P, 9),
            true,
            "the user's game looks for servers in the LAN room, in which they are",
        ),
        (
            udp(us, P, SUBNET, Q, 9),
            udp(them, Q, us, P, 9),
            true,
            "the same by the other broadcast address",
        ),
        (
            udp(us, P, MINECRAFT, 4445, 9),
            udp(them, 4445, us, P, 9),
            false,
            "nobody answers an announcement directly",
        ),
    ];
    for (sent, answer, opens, why) in &ways {
        for port in [Client, Server, ClosedServer] {
            let mut t = Test::new(&[]);
            t.allow(&[(2, &[ROOM]), (3, &[OTHER])]);
            if port != Client {
                t.host(OTHER, &[Port::Tcp(P), Port::Udp(P)]);
            }
            if port == ClosedServer {
                t.host(OTHER, &[]);
            }
            t.send(sent).unwrap();
            // Only the hosting decides who reaches a server.
            let expected = match *opens && port == Client {
                true => Ok(()),
                false => Err(Drop::ClosedPort),
            };
            assert_eq!(t.receive(2, answer), expected, "{port:?}: {why}");
        }
    }

    // A ping has no port. Its answer comes only from whom we asked.
    let mut t = Test::new(&[]);
    t.send(&ping(us, them, 7, true)).unwrap();
    assert_eq!(t.receive(2, &ping(them, us, 7, true)), Err(Drop::ClosedPort));
    t.send(&ping(us, them, 7, false)).unwrap();
    assert_eq!(t.receive(2, &ping(them, us, 7, true)), Ok(()));
    assert_eq!(t.receive(2, &ping(them, us, 7, false)), Err(Drop::ClosedPort));
}

#[test]
fn a_way_from_before_does_not_lead_to_a_server() {
    let mut t = Test::new(&[]);
    t.allow(&[(2, &[ROOM]), (3, &[OTHER])]);
    let to_us = udp(ip(2), 5000, ip(1), 4000, 9);
    for destination in [ip(2), EVERYONE] {
        t.send(&udp(ip(1), 4000, destination, 5000, 9)).unwrap();
        assert_eq!(t.receive(2, &to_us), Ok(()));
        t.host(OTHER, &[Port::Udp(4000)]);
        assert_eq!(t.receive(2, &to_us), Err(Drop::ClosedPort));
        t.host(OTHER, &[]);
        assert_eq!(t.receive(2, &to_us), Err(Drop::ClosedPort));
        t.wait(120);
    }
}

#[test]
fn whoever_loses_the_hosting_room_loses_the_server() {
    let to_us = udp(ip(2), 5000, ip(1), 4000, 9);
    let mut t = Test::new(&[Port::Udp(4000)]);
    t.allow(&[(2, &[ROOM, OTHER])]);
    assert_eq!(t.receive(2, &to_us), Ok(()));
    // Removed, or the room is switched off here; they still share another one.
    t.allow(&[(2, &[OTHER])]);
    for _ in 0..100 {
        t.send(&udp(ip(1), 4000, ip(2), 5000, 9)).unwrap();
        assert_eq!(t.receive(2, &to_us), Err(Drop::ClosedPort));
        t.wait(60);
    }
}

/// Cuts the packet after `at` bytes of its payload.
fn fragments(packet: &[u8], at: usize) -> [Vec<u8>; 2] {
    let part = |bytes: &[u8], offset: usize, more: bool| {
        let mut p = [&packet[..20], bytes].concat();
        let length = p.len() as u16;
        p[2..4].copy_from_slice(&length.to_be_bytes());
        p[4..6].copy_from_slice(&77u16.to_be_bytes());
        p[6..8].copy_from_slice(&((offset / 8) as u16 | u16::from(more) << 13).to_be_bytes());
        p
    };
    [
        part(&packet[20..20 + at], 0, true),
        part(&packet[20 + at..], at, false),
    ]
}

#[test]
fn new_traffic_only_to_open_ports() {
    let mut t = Test::new(&[Port::Udp(3979), Port::Tcp(4000)]);
    for to in [ip(1), EVERYONE, SUBNET] {
        assert_eq!(t.receive(2, &udp(ip(2), 5000, to, 3979, 9)), Ok(()));
        assert_eq!(
            t.receive(2, &udp(ip(2), 5000, to, 3980, 9)),
            Err(Drop::ClosedPort)
        );
        assert_eq!(
            t.receive(2, &udp(ip(2), 3979, to, 4000, 9)),
            Err(Drop::ClosedPort)
        );
    }
    assert_eq!(t.receive(2, &tcp(ip(2), 5000, ip(1), 4000, "s")), Ok(()));
    assert_eq!(
        t.receive(2, &tcp(ip(2), 5000, ip(1), 3979, "s")),
        Err(Drop::ClosedPort)
    );
    assert_eq!(
        t.receive(2, &tcp(ip(2), 5000, ip(1), 3979, "a")),
        Err(Drop::ClosedPort)
    );
    assert_eq!(
        t.receive(2, &tcp(ip(2), 5000, EVERYONE, 4000, "s")),
        Err(Drop::Protocol)
    );
}

#[test]
fn nothing_is_open_by_default() {
    let mut t = Test::new(&[]);
    for port in 1..=u16::MAX {
        assert!(t.receive(2, &udp(ip(2), port, ip(1), port, 0)).is_err());
        assert!(t.receive(2, &tcp(ip(2), 5000, ip(1), port, "s")).is_err());
    }
    assert_eq!(t.receive(2, &ping(ip(2), ip(1), 7, false)), Err(Drop::ClosedPort));
}

#[test]
fn forbidden_ports_stay_closed_even_when_asked_for() {
    let mut t = Test::new(&[]);
    for port in [135, 137, 138, 139, 445, 3389, 5985, 5986] {
        assert!(NEVER_OPEN.contains(&port));
        for p in [Port::Tcp(port), Port::Udp(port)] {
            let result = t.filter.set_hosted(&[hosted(ROOM, p)], t.moment());
            assert_eq!(result, Err(Refused::NeverOpen));
        }
        assert_eq!(
            t.receive(2, &tcp(ip(2), 5000, ip(1), port, "s")),
            Err(Drop::NeverOpen)
        );
        assert_eq!(
            t.receive(2, &udp(ip(2), 5000, EVERYONE, port, 9)),
            Err(Drop::NeverOpen)
        );
        // Not even as an answer.
        t.send(&udp(ip(1), port, ip(2), 6000, 9)).unwrap();
        assert_eq!(
            t.receive(2, &udp(ip(2), 6000, ip(1), port, 9)),
            Err(Drop::NeverOpen)
        );
        // Nor do we ask for them: a link to a shared folder would show who is logged in here.
        assert_eq!(t.send(&tcp(ip(1), 5000, ip(2), port, "s")), Err(Drop::NeverOpen));
        assert_eq!(t.send(&udp(ip(1), 5000, ip(2), port, 9)), Err(Drop::NeverOpen));
    }
    let result = t.filter.set_hosted(&[hosted(ROOM, Port::Tcp(0))], t.moment());
    assert_eq!(result, Err(Refused::NeverOpen));
    let many = vec![hosted(ROOM, Port::Tcp(80)); MAX_HOSTED + 1];
    assert_eq!(t.filter.set_hosted(&many, t.moment()), Err(Refused::Limit));
}

#[test]
fn a_spoofed_source_is_dropped() {
    let mut t = Test::new(&[Port::Udp(3979)]);
    for source in [ip(3), ip(1), ip(9), [127, 0, 0, 1], [192, 168, 1, 1]] {
        assert_eq!(
            t.receive(2, &udp(source, 5000, ip(1), 3979, 9)),
            Err(Drop::WrongSource)
        );
        assert_eq!(
            t.receive(2, &udp(source, 5000, EVERYONE, 3979, 9)),
            Err(Drop::WrongSource)
        );
    }
    assert_eq!(
        t.send(&udp([192, 168, 1, 5], 5000, ip(2), 3979, 9)),
        Err(Drop::WrongSource)
    );
}

#[test]
fn other_destinations_are_dropped() {
    let mut t = Test::new(&[Port::Udp(3979)]);
    for to in [
        ip(2),
        ip(3),
        ip(0),
        [127, 0, 0, 1],
        [192, 168, 1, 1],
        [192, 168, 1, 255],
        [224, 0, 0, 251],
    ] {
        assert_eq!(
            t.receive(2, &udp(ip(2), 5000, to, 3979, 9)),
            Err(Drop::WrongDestination)
        );
    }
    for to in [ip(1), ip(9), [8, 8, 8, 8], [224, 0, 0, 251], [239, 255, 255, 250]] {
        assert!(t.send(&udp(ip(1), 5000, to, 3979, 9)).is_err());
    }
}

/// Member 2 is known here under another address than its own, as somebody else had that first.
const SHOWN: [u8; 4] = [10, 213, 9, 9];

fn shown_elsewhere(open: &[Port]) -> Test {
    let mut t = Test::new(open);
    t.allow_at(&[(2, SHOWN, &[ROOM]), (3, ip(3), &[ROOM])]);
    t
}

#[test]
fn a_peer_with_another_address_here() {
    let mut t = shown_elsewhere(&[Port::Tcp(4000), Port::Ping]);
    let peer = |n| Target::Peer(id(n));
    // There and back, with checksums as if made that way.
    let (target, sent) = t.leave(&udp(ip(1), 5000, SHOWN, 6000, 9)).unwrap();
    assert_eq!((target, sent), (peer(2), udp(ip(1), 5000, ip(2), 6000, 9)));
    let answer = t.enter(2, &udp(ip(2), 6000, ip(1), 5000, 9));
    assert_eq!(answer, Ok(udp(SHOWN, 6000, ip(1), 5000, 9)));
    let (target, sent) = t.leave(&tcp(ip(1), 5000, SHOWN, 80, "s")).unwrap();
    assert_eq!((target, sent), (peer(2), tcp(ip(1), 5000, ip(2), 80, "s")));
    let answer = t.enter(2, &tcp(ip(2), 80, ip(1), 5000, "sa"));
    assert_eq!(answer, Ok(tcp(SHOWN, 80, ip(1), 5000, "sa")));
    let asked = t.enter(2, &ping(ip(2), ip(1), 7, false));
    assert_eq!(asked, Ok(ping(SHOWN, ip(1), 7, false)));
    let (_, sent) = t.leave(&ping(ip(1), SHOWN, 7, true)).unwrap();
    assert_eq!(sent, ping(ip(1), ip(2), 7, true));

    // The port rules are the same, and the others are not touched.
    let closed = t.enter(2, &tcp(ip(2), 9, ip(1), 4001, "s"));
    assert_eq!(closed, Err(Drop::ClosedPort));
    assert!(t.enter(2, &tcp(ip(2), 9, ip(1), 4000, "s")).is_ok());
    let packet = udp(ip(1), 5000, ip(3), 6000, 9);
    assert_eq!(t.leave(&packet), Ok((peer(3), packet)));
    // Nobody is at the address that it has at home.
    let gone = t.leave(&udp(ip(1), 5000, ip(2), 6000, 9));
    assert_eq!(gone.err(), Some(Drop::WrongDestination));
}

#[test]
fn nobody_passes_for_somebody_else() {
    let mut t = shown_elsewhere(&[Port::Udp(3979)]);
    for to in [ip(1), EVERYONE] {
        // Only the address that follows from the key of the connection, not even the one that it has here.
        for source in [SHOWN, ip(3), ip(1), ip(9), [192, 168, 1, 1]] {
            let result = t.enter(2, &udp(source, 5000, to, 3979, 9));
            assert_eq!(result, Err(Drop::WrongSource));
        }
        let result = t.enter(3, &udp(ip(2), 5000, to, 3979, 9));
        assert_eq!(result, Err(Drop::WrongSource));
        assert_eq!(
            t.enter(2, &udp(ip(2), 5000, to, 3979, 9)),
            Ok(udp(SHOWN, 5000, to, 3979, 9))
        );
    }
    let other = t.enter(2, &udp(ip(2), 5000, ip(3), 3979, 9));
    assert_eq!(other, Err(Drop::WrongDestination));
    assert_eq!(
        t.enter(9, &udp(ip(9), 5000, ip(1), 3979, 9)),
        Err(Drop::NotAMember)
    );
    // Neither does a packet that is refused for its form.
    assert_eq!(t.enter(2, b""), Err(Drop::Malformed));
}

/// Two friends with one home address, and one that has the same as this device.
#[test]
fn those_who_share_a_home_address_stay_apart() {
    let [a, b] = twins().map(|key| key.id());
    let home = alan_core::addresses::home(&a);
    let mut t = Test::new(&[]);
    let mut apart = |me: Id, mine: [u8; 4], peers: &[(Id, [u8; 4])]| {
        let rooms = || [(id(ROOM), NOW + DAY)].into();
        let peer = |(id, ip): &(Id, [u8; 4])| {
            let ip = (*ip).into();
            (*id, PeerAccess { ip, rooms: rooms() })
        };
        let access = Access {
            me,
            ip: mine.into(),
            peers: peers.iter().map(peer).collect(),
        };
        t.filter.set_access(&access, t.moment());
        for (n, (peer, shown)) in (0..).zip(peers) {
            let mut packet = udp(mine, 5000 + n, *shown, 6000, 9);
            let target = t.filter.leave(&mut packet, t.now);
            assert_eq!(target, Ok(Target::Peer(*peer)));
            assert_eq!(packet, udp(mine, 5000 + n, home.octets(), 6000, 9));
            // An answer from the other one is not an answer.
            for (from, address) in peers {
                let mut answer = udp(home.octets(), 6000, mine, 5000 + n, 9);
                let result = t.filter.enter(from, &mut answer, t.now);
                if from == peer {
                    assert_eq!(result, Ok(()));
                    assert_eq!(answer, udp(*address, 6000, mine, 5000 + n, 9));
                } else {
                    assert_eq!(result, Err(Drop::ClosedPort));
                }
            }
        }
    };
    apart(id(1), ip(1), &[(a, home.octets()), (b, SHOWN)]);
    apart(a, home.octets(), &[(b, SHOWN)]);
}

#[test]
fn fragments_of_a_peer_with_another_address_here() {
    let mut t = shown_elsewhere(&[Port::Udp(3979)]);
    let theirs = fragments(&udp(ip(2), 5000, ip(1), 3979, 2000), 800);
    let expected = fragments(&udp(SHOWN, 5000, ip(1), 3979, 2000), 800);
    assert_eq!(t.enter(2, &theirs[1]), Err(Drop::HeldFragment));
    assert_eq!(t.enter(2, &theirs[0]).as_ref(), Ok(&expected[0]));
    assert_eq!(t.filter.released(&id(2), t.now), [expected[1].clone()]);

    let ours = fragments(&udp(ip(1), 3979, SHOWN, 5000, 2000), 800);
    let expected = fragments(&udp(ip(1), 3979, ip(2), 5000, 2000), 800);
    for (part, expected) in ours.iter().zip(expected) {
        assert_eq!(t.leave(part).unwrap().1, expected);
    }
}

/// An error would name addresses inside, and is refused as before.
#[test]
fn icmp_errors_do_not_pass() {
    let mut t = shown_elsewhere(&[Port::Ping]);
    let error = |from, to, quote: &[u8]| {
        let mut packet = Vec::new();
        let b = PacketBuilder::ipv4(from, to, 64).icmpv4_raw(3, 3, [0; 4]);
        b.write(&mut packet, quote).unwrap();
        packet
    };
    let packet = error(ip(2), ip(1), &udp(ip(1), 5000, ip(2), 6000, 9));
    assert_eq!(t.enter(2, &packet), Err(Drop::Protocol));
    let packet = error(ip(1), SHOWN, &udp(SHOWN, 5000, ip(1), 6000, 9));
    assert_eq!(t.leave(&packet).err(), Some(Drop::Protocol));
}

#[test]
fn only_members_that_may_talk_to_us() {
    let mut t = Test::new(&[Port::Udp(3979)]);
    let from = |n| udp(ip(n), 5000, ip(1), 3979, 9);
    assert_eq!(t.receive(9, &from(9)), Err(Drop::NotAMember));
    assert_eq!(t.receive(1, &from(1)), Err(Drop::NotAMember));

    t.allow(&[(2, &[ROOM])]);
    assert_eq!(t.receive(2, &from(2)), Ok(()));
    assert_eq!(t.receive(3, &from(3)), Err(Drop::NotAMember));
    assert_eq!(
        t.send(&udp(ip(1), 5000, ip(3), 1, 9)),
        Err(Drop::WrongDestination)
    );
    // The permission ends by itself when the list expires.
    t.wait(30 * DAY - 1);
    assert_eq!(t.receive(2, &from(2)), Ok(()));
    t.wait(1);
    assert_eq!(t.receive(2, &from(2)), Err(Drop::NotAMember));
    assert_eq!(t.send(&udp(ip(1), 5000, ip(2), 1, 9)), Err(Drop::NotAMember));

    let mut empty = Filter::new();
    assert_eq!(empty.inbound(&id(2), &from(2), t.now), Err(Drop::NotAMember));
    assert_eq!(empty.outbound(&from(2), t.now), Err(Drop::NotAMember));
}

#[test]
fn a_new_owner_of_an_address_inherits_nothing() {
    let mut t = Test::new(&[]);
    t.send(&udp(ip(1), 5000, ip(2), 6000, 9)).unwrap();
    t.allow_at(&[(2, ip(4), &[ROOM]), (3, ip(2), &[ROOM])]);
    assert_eq!(
        t.receive(3, &udp(ip(2), 6000, ip(1), 5000, 9)),
        Err(Drop::ClosedPort)
    );
    assert_eq!(
        t.receive(2, &udp(ip(4), 6000, ip(1), 5000, 9)),
        Err(Drop::ClosedPort)
    );
}

#[test]
fn a_port_is_open_to_its_room_only() {
    let mut t = Test::new(&[Port::Udp(3979), Port::Tcp(4000), Port::Ping]);
    t.allow(&[(2, &[ROOM]), (3, &[OTHER]), (4, &[ROOM, OTHER])]);
    for (n, expected) in [(2, Ok(())), (3, Err(Drop::ClosedPort)), (4, Ok(()))] {
        for packet in [
            udp(ip(n), 5000, ip(1), 3979, 9),
            udp(ip(n), 5000, EVERYONE, 3979, 9),
            tcp(ip(n), 5000, ip(1), 4000, "s"),
            ping(ip(n), ip(1), 7, false),
        ] {
            assert_eq!(t.receive(n, &packet), expected, "{n}");
        }
    }
    // What the server sends to somebody of another room opens nothing.
    t.send(&udp(ip(1), 3979, ip(3), 5000, 9)).unwrap();
    assert_eq!(
        t.receive(3, &udp(ip(3), 5000, ip(1), 3979, 9)),
        Err(Drop::ClosedPort)
    );
}

#[test]
fn closing_a_port_closes_it_although_the_server_still_sends() {
    let to_us = udp(ip(2), 5000, ip(1), 3979, 9);
    let from_us = udp(ip(1), 3979, ip(2), 5000, 9);
    let mut t = Test::new(&[Port::Udp(3979)]);
    assert_eq!(t.receive(2, &to_us), Ok(()));
    t.host(ROOM, &[]);
    for _ in 0..60 {
        t.wait(10);
        t.send(&from_us).unwrap();
        assert_eq!(t.receive(2, &to_us), Err(Drop::ClosedPort));
    }
    // A server also announces itself, and sends to those who are gone from every room.
    for packet in [
        udp(ip(1), 3979, EVERYONE, 5000, 9),
        udp(ip(1), 3979, ip(7), 5000, 9),
    ] {
        t.wait(119);
        let _ = t.send(&packet);
        assert_eq!(t.receive(2, &to_us), Err(Drop::ClosedPort));
    }
    // Once it is silent, the port is free for a game that joins somebody else's server from it.
    t.wait(120);
    t.send(&from_us).unwrap();
    assert_eq!(t.receive(2, &to_us), Ok(()));

    // The same when the time that was set for it runs out.
    let mut t = Test::new(&[]);
    let mut h = hosted(ROOM, Port::Udp(3979));
    h.expires = Some(NOW + 60);
    t.filter.set_hosted(&[h], t.moment()).unwrap();
    t.wait(59);
    assert_eq!(t.receive(2, &to_us), Ok(()));
    t.wait(1);
    t.send(&from_us).unwrap();
    assert_eq!(t.receive(2, &to_us), Err(Drop::ClosedPort));

    // Accepting a connection is not starting one.
    t.send(&tcp(ip(1), 4000, ip(2), 5000, "sa")).unwrap();
    assert_eq!(
        t.receive(2, &tcp(ip(2), 5000, ip(1), 4000, "a")),
        Err(Drop::ClosedPort)
    );
}

#[test]
fn broadcasts_go_to_the_lan_room() {
    let mut t = Test::new(&[]);
    t.allow(&[(2, &[ROOM]), (3, &[OTHER]), (4, &[ROOM, OTHER])]);
    let targets = |t: &mut Test, packet: &[u8]| match t.send(packet) {
        Ok(Target::Peers(mut ids)) => {
            ids.sort();
            ids
        }
        other => panic!("{other:?}"),
    };
    let sorted = |list: &[u8]| {
        let mut ids: Vec<_> = list.iter().map(|n| id(*n)).collect();
        ids.sort();
        ids
    };
    let packet = udp(ip(1), 5000, EVERYONE, 3979, 9);
    assert_eq!(targets(&mut t, &packet), sorted(&[2, 4]));
    let answer = |n| udp(ip(n), 3979, ip(1), 5000, 9);
    assert_eq!(t.receive(2, &answer(2)), Ok(()));
    assert_eq!(t.receive(3, &answer(3)), Err(Drop::ClosedPort));

    t.filter.set_lan_room(Some(id(OTHER)));
    assert_eq!(targets(&mut t, &packet), sorted(&[3, 4]));
    t.filter.set_lan_room(None);
    assert_eq!(t.send(&packet), Err(Drop::NoLanRoom));
    assert_eq!(
        t.send(&udp(ip(1), 5000, MINECRAFT, 4445, 9)),
        Err(Drop::NoLanRoom)
    );
}

#[test]
fn announcements_of_games() {
    let mut t = Test::new(&[]);
    t.allow(&[(2, &[ROOM]), (3, &[OTHER])]);
    let minecraft = |n| udp(ip(n), 5000, MINECRAFT, 4445, 9);
    let port = ANNOUNCEMENTS[0].0;
    let announced = |n| udp(ip(n), 5000, EVERYONE, port, 9);
    assert_eq!(t.send(&minecraft(1)), Ok(Target::Peers(vec![id(2)])));
    // Off by default.
    assert_eq!(t.receive(2, &minecraft(2)), Err(Drop::WrongDestination));
    assert_eq!(t.receive(2, &announced(2)), Err(Drop::ClosedPort));

    t.filter.set_find_lan_games(true);
    assert_eq!(t.receive(2, &minecraft(2)), Ok(()));
    assert_eq!(t.receive(2, &announced(2)), Ok(()));
    assert_eq!(t.receive(3, &minecraft(3)), Err(Drop::WrongDestination));
    assert_eq!(t.receive(3, &announced(3)), Err(Drop::ClosedPort));
    // Only announcements: no other port, group or kind, and nothing sent to us alone.
    for packet in [
        udp(ip(2), 5000, MINECRAFT, 4446, 9),
        udp(ip(2), 5000, [224, 0, 2, 61], 4445, 9),
        udp(ip(2), 5000, [224, 0, 0, 251], 5353, 9),
        udp(ip(2), 5000, [239, 255, 255, 250], 1900, 9),
        udp(ip(2), 5000, EVERYONE, 4445, 9),
        udp(ip(2), 5000, ip(1), 4445, 9),
        udp(ip(2), 5000, ip(1), port, 9),
        tcp(ip(2), 5000, MINECRAFT, 4445, "s"),
        ping(ip(2), MINECRAFT, 7, false),
    ] {
        assert!(t.receive(2, &packet).is_err());
    }
    assert_eq!(
        t.send(&udp(ip(1), 5000, MINECRAFT, 80, 9)),
        Err(Drop::WrongDestination)
    );
    assert!(ANNOUNCEMENTS.iter().all(|(p, _)| !NEVER_OPEN.contains(p)));

    t.filter.set_lan_room(None);
    assert!(t.receive(2, &minecraft(2)).is_err() && t.receive(2, &announced(2)).is_err());
}

#[test]
fn the_name_server_is_our_own() {
    let mut t = Test::new(&[Port::Udp(53)]);
    assert_eq!(
        t.send(&udp(ip(1), 5000, NAME_SERVER, 53, 9)),
        Ok(Target::NameServer)
    );
    assert_eq!(
        t.send(&tcp(ip(1), 5000, NAME_SERVER, 53, "s")),
        Ok(Target::NameServer)
    );
    assert_eq!(
        t.send(&udp(ip(1), 5000, NAME_SERVER, 54, 9)),
        Err(Drop::WrongDestination)
    );
    assert_eq!(
        t.receive(2, &udp(ip(2), 5000, NAME_SERVER, 53, 9)),
        Err(Drop::WrongDestination)
    );
    assert_eq!(
        t.receive(2, &udp(NAME_SERVER, 53, ip(1), 5000, 9)),
        Err(Drop::WrongSource)
    );
}

#[test]
fn udp_answers() {
    let mut t = Test::new(&[]);
    assert_eq!(t.send(&udp(ip(1), 5000, ip(2), 6000, 9)), Ok(Target::Peer(id(2))));
    let answer = udp(ip(2), 6000, ip(1), 5000, 9);
    assert_eq!(t.receive(2, &answer), Ok(()));
    assert_eq!(
        t.receive(3, &udp(ip(3), 6000, ip(1), 5000, 9)),
        Err(Drop::ClosedPort)
    );
    assert_eq!(
        t.receive(2, &udp(ip(2), 6001, ip(1), 5000, 9)),
        Err(Drop::ClosedPort)
    );
    assert_eq!(
        t.receive(2, &udp(ip(2), 6000, ip(1), 5001, 9)),
        Err(Drop::ClosedPort)
    );
    assert_eq!(
        t.receive(2, &udp(ip(2), 6000, EVERYONE, 5000, 9)),
        Err(Drop::ClosedPort)
    );
    assert_eq!(
        t.receive(2, &tcp(ip(2), 6000, ip(1), 5000, "a")),
        Err(Drop::ClosedPort)
    );
    t.wait(119);
    // The peer cannot keep the port open by itself.
    assert_eq!(t.receive(2, &answer), Ok(()));
    t.wait(1);
    assert_eq!(t.receive(2, &answer), Err(Drop::ClosedPort));
}

#[test]
fn tcp_answers() {
    let mut t = Test::new(&[]);
    let from_them = |flags| tcp(ip(2), 80, ip(1), 5000, flags);
    let from_us = |flags| tcp(ip(1), 5000, ip(2), 80, flags);
    // Without a SYN of ours there is no connection.
    t.send(&from_us("a")).unwrap();
    assert_eq!(t.receive(2, &from_them("a")), Err(Drop::ClosedPort));

    t.send(&from_us("s")).unwrap();
    assert_eq!(t.receive(2, &from_them("s")), Err(Drop::ClosedPort));
    assert_eq!(t.receive(2, &from_them("sa")), Ok(()));
    t.wait(3000);
    t.send(&from_us("a")).unwrap();
    t.wait(3000);
    assert_eq!(t.receive(2, &from_them("a")), Ok(()));

    t.send(&from_us("fa")).unwrap();
    assert_eq!(t.receive(2, &from_them("fa")), Ok(()));
    t.send(&from_us("a")).unwrap();
    t.wait(120);
    assert_eq!(t.receive(2, &from_them("a")), Err(Drop::ClosedPort));

    t.send(&from_us("s")).unwrap();
    t.send(&from_us("r")).unwrap();
    assert_eq!(t.receive(2, &from_them("sa")), Err(Drop::ClosedPort));
}

#[test]
fn ping_answers() {
    let mut t = Test::new(&[]);
    t.send(&ping(ip(1), ip(2), 7, false)).unwrap();
    assert_eq!(t.receive(2, &ping(ip(2), ip(1), 7, true)), Ok(()));
    assert_eq!(t.receive(2, &ping(ip(2), ip(1), 8, true)), Err(Drop::ClosedPort));
    assert_eq!(t.receive(3, &ping(ip(3), ip(1), 7, true)), Err(Drop::ClosedPort));
    assert_eq!(t.receive(2, &ping(ip(2), ip(1), 7, false)), Err(Drop::ClosedPort));
    t.wait(30);
    assert_eq!(t.receive(2, &ping(ip(2), ip(1), 7, true)), Err(Drop::ClosedPort));

    let mut t = Test::new(&[Port::Ping]);
    assert_eq!(t.receive(2, &ping(ip(2), ip(1), 7, false)), Ok(()));
    assert_eq!(
        t.receive(2, &ping(ip(2), EVERYONE, 7, false)),
        Err(Drop::Protocol)
    );
}

#[test]
fn broadcast_answers() {
    for to in [EVERYONE, SUBNET] {
        let mut t = Test::new(&[]);
        let answer = |n, from, to| udp(ip(n), from, ip(1), to, 9);
        assert_eq!(t.receive(2, &answer(2, 3979, 5000)), Err(Drop::ClosedPort));
        assert!(matches!(
            t.send(&udp(ip(1), 5000, to, 3979, 9)),
            Ok(Target::Peers(_))
        ));
        t.wait(29);
        assert_eq!(t.receive(2, &answer(2, 3979, 5000)), Ok(()));
        assert_eq!(t.receive(3, &answer(3, 3979, 5000)), Ok(()));
        assert_eq!(t.receive(2, &answer(2, 3980, 5000)), Err(Drop::ClosedPort));
        assert_eq!(t.receive(2, &answer(2, 3979, 5001)), Err(Drop::ClosedPort));
        assert_eq!(t.receive(9, &answer(9, 3979, 5000)), Err(Drop::NotAMember));
        assert_eq!(
            t.receive(2, &udp(ip(2), 3979, EVERYONE, 5000, 9)),
            Err(Drop::ClosedPort)
        );
        assert_eq!(
            t.receive(2, &tcp(ip(2), 3979, ip(1), 5000, "sa")),
            Err(Drop::ClosedPort)
        );
        t.wait(1);
        assert_eq!(t.receive(2, &answer(2, 3979, 5000)), Err(Drop::ClosedPort));
    }
}

#[test]
fn noisy_broadcasts_stay_here() {
    let mut t = Test::new(&[]);
    for port in [137, 138, 1900, 5353, 5355, 3702] {
        for to in [EVERYONE, SUBNET] {
            assert_eq!(t.send(&udp(ip(1), 5000, to, port, 9)), Err(Drop::NoisyBroadcast));
        }
        assert_eq!(
            t.receive(2, &udp(ip(2), port, ip(1), 5000, 9)),
            Err(Drop::ClosedPort)
        );
    }
    assert_eq!(t.send(&tcp(ip(1), 5000, EVERYONE, 80, "s")), Err(Drop::Protocol));
}

#[test]
fn iroh_does_not_run_through_its_own_tunnel() {
    let mut t = Test::new(&[Port::Udp(7777)]);
    t.filter.tunnel_ports = vec![7777];
    assert_eq!(t.send(&udp(ip(1), 7777, ip(2), 8888, 9)), Err(Drop::OwnTunnel));
    assert_eq!(
        t.receive(2, &udp(ip(2), 8888, ip(1), 7777, 9)),
        Err(Drop::OwnTunnel)
    );
}

#[test]
fn fragments_follow_their_first_part() {
    let open = &[Port::Udp(3979), Port::Tcp(4000)];
    let allowed = fragments(&udp(ip(2), 5000, ip(1), 3979, 2000), 800);
    let closed = fragments(&udp(ip(2), 5000, ip(1), 3980, 2000), 800);

    let mut t = Test::new(open);
    assert_eq!(t.receive(2, &allowed[1]), Err(Drop::HeldFragment));
    assert_eq!(t.receive(2, &closed[0]), Err(Drop::ClosedPort));
    assert_eq!(t.receive(2, &closed[1]), Err(Drop::HeldFragment));
    assert_eq!(t.receive(2, &allowed[0]), Ok(()));
    assert_eq!(t.receive(2, &allowed[1]), Ok(()));
    let mut other_id = allowed[1].clone();
    other_id[5] ^= 1;
    assert_eq!(t.receive(2, &other_id), Err(Drop::HeldFragment));
    assert_eq!(t.receive(3, &allowed[1]), Err(Drop::WrongSource));
    t.wait(30);
    assert_eq!(t.receive(2, &allowed[1]), Err(Drop::HeldFragment));

    // A later part must not overwrite the header that was checked.
    let mut t = Test::new(open);
    assert_eq!(t.receive(2, &allowed[0]), Ok(()));
    let overlap = &fragments(&udp(ip(2), 5000, ip(1), 3979, 2000), 8)[1];
    assert_eq!(t.receive(2, overlap), Err(Drop::Fragment));
    // The first part must hold the whole TCP header.
    let tiny = &fragments(&tcp(ip(2), 5000, ip(1), 4000, "s"), 8)[0];
    assert_eq!(t.receive(2, tiny), Err(Drop::Malformed));

    // Outbound: the parts of a broadcast that stays here stay here too.
    let mut t = Test::new(&[]);
    let noisy = fragments(&udp(ip(1), 5000, EVERYONE, 1900, 2000), 800);
    assert!(t.send(&noisy[0]).is_err() && t.send(&noisy[1]).is_err());
    let good = fragments(&udp(ip(1), 5000, EVERYONE, 3979, 2000), 800);
    assert!(t.send(&good[0]).is_ok() && t.send(&good[1]).is_ok());
}

#[test]
fn fragments_that_arrive_out_of_order() {
    let allowed = fragments(&udp(ip(2), 5000, ip(1), 3979, 2000), 800);
    let closed = fragments(&udp(ip(2), 5000, ip(1), 3980, 2000), 800);
    let released = |t: &mut Test| t.filter.released(&id(2), t.now);

    let mut t = Test::new(&[Port::Udp(3979)]);
    assert_eq!(t.receive(2, &allowed[1]), Err(Drop::HeldFragment));
    assert!(released(&mut t).is_empty());
    assert_eq!(t.receive(2, &allowed[0]), Ok(()));
    assert_eq!(released(&mut t), [allowed[1].clone()]);
    assert!(released(&mut t).is_empty());

    // Not if the first part is refused, nor if they overlap, nor much later.
    let mut t = Test::new(&[Port::Udp(3979)]);
    assert_eq!(t.receive(2, &closed[1]), Err(Drop::HeldFragment));
    assert_eq!(t.receive(2, &closed[0]), Err(Drop::ClosedPort));
    assert!(released(&mut t).is_empty());

    let mut t = Test::new(&[Port::Udp(3979)]);
    let overlap = &fragments(&udp(ip(2), 5000, ip(1), 3979, 2000), 8)[1];
    assert_eq!(t.receive(2, overlap), Err(Drop::HeldFragment));
    assert_eq!(t.receive(2, &allowed[0]), Ok(()));
    assert!(released(&mut t).is_empty());

    let mut t = Test::new(&[Port::Udp(3979)]);
    assert_eq!(t.receive(2, &allowed[1]), Err(Drop::HeldFragment));
    t.wait(1);
    assert_eq!(t.receive(2, &allowed[0]), Ok(()));
    assert!(released(&mut t).is_empty());

    // A flood is held up to a limit.
    let mut t = Test::new(&[]);
    let held = |r| r == Err(Drop::HeldFragment);
    let count = (0..1000).filter(|_| held(t.receive(2, &allowed[1]))).count();
    assert_eq!(count, 32);
}

#[test]
fn malformed_and_unknown_packets_are_dropped() {
    let mut t = Test::new(&[Port::Udp(3979), Port::Tcp(3979), Port::Ping]);
    let good = udp(ip(2), 5000, ip(1), 3979, 32);
    assert_eq!(t.receive(2, &good), Ok(()));
    for length in 0..good.len() {
        assert_eq!(t.receive(2, &good[..length]), Err(Drop::Malformed), "{length}");
    }
    assert_eq!(t.receive(2, &[&good[..], b"x"].concat()), Err(Drop::Malformed));
    let changed = |at: usize, value: u8| {
        let mut p = good.clone();
        p[at] = value;
        p
    };
    assert_eq!(t.receive(2, &changed(0, 0x65)), Err(Drop::Ipv6));
    assert_eq!(t.receive(2, &changed(0, 0x46)), Err(Drop::IpOptions));
    assert_eq!(t.receive(2, &changed(0, 0x44)), Err(Drop::Malformed));
    assert_eq!(t.receive(2, &changed(25, 200)), Err(Drop::Malformed));
    for protocol in [0, 2, 4, 41, 47, 50, 58, 132, 255] {
        assert_eq!(
            t.receive(2, &changed(9, protocol)),
            Err(Drop::Protocol),
            "{protocol}"
        );
    }
    // ICMP other than ping, such as a redirect.
    let mut redirect = ping(ip(2), ip(1), 7, false);
    redirect[20] = 5;
    assert_eq!(t.receive(2, &redirect), Err(Drop::Protocol));

    // Random bytes behind a valid header start never panic.
    let mut x = 1u32;
    for _ in 0..50_000 {
        let mut p = good.clone();
        for _ in 0..4 {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let at = (x >> 16) as usize % p.len();
            p[at] = (x >> 8) as u8;
        }
        let _ = t.receive(2, &p);
        let _ = t.send(&p);
    }
}

#[test]
fn a_flood_does_not_push_out_the_answers_of_others() {
    let mut t = Test::new(&[Port::Tcp(4000)]);
    t.send(&udp(ip(1), 5000, ip(2), 6000, 9)).unwrap();
    // Our system answers connection attempts of member 2: that must not fill the table.
    for port in (1..=20_000).filter(|p| !NEVER_OPEN.contains(p)) {
        t.now += Duration::from_millis(1);
        t.receive(2, &tcp(ip(2), port, ip(1), 4000, "s")).unwrap();
        t.send(&tcp(ip(1), 4000, ip(2), port, "sa")).unwrap();
    }
    assert_eq!(t.receive(2, &udp(ip(2), 6000, ip(1), 5000, 9)), Ok(()));
    // Even our own traffic to member 3 leaves member 2 alone.
    for port in (1..=20_000).filter(|p| !NEVER_OPEN.contains(p)) {
        t.now += Duration::from_millis(1);
        t.send(&udp(ip(1), 5000, ip(3), port, 9)).unwrap();
    }
    assert_eq!(t.receive(2, &udp(ip(2), 6000, ip(1), 5000, 9)), Ok(()));
    assert_eq!(
        t.receive(3, &udp(ip(3), 1, ip(1), 5000, 9)),
        Err(Drop::ClosedPort)
    );
    assert_eq!(t.receive(3, &udp(ip(3), 20_000, ip(1), 5000, 9)), Ok(()));
}
