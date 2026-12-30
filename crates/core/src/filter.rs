//! Every decision about a packet. No I/O; the caller passes the time.
//!
//! `outbound` sees what the system sends into the adapter, `inbound` what a peer sent us. Anything that no rule
//! allows is an `Err` with the reason.
//!
//! Both know a peer by its address on this device, as everything on this device does. Between devices, packets carry
//! the home addresses of both. `leave` and `enter` are the only place where one becomes the other.

use std::{
    collections::HashMap,
    hash::Hash,
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use etherparse::{IpNumber, Ipv4HeaderSlice, TcpHeaderSlice};
use serde::{Deserialize, Serialize};

use crate::{
    Id, Refused, Result as Checked,
    addresses::home,
    dns::NAME_SERVER,
    readdress::{End, readdress},
    rooms::Access,
};

pub const NEVER_OPEN: [u16; 8] = [135, 137, 138, 139, 445, 3389, 5985, 5986];
const NO_BROADCAST: [u16; 6] = [137, 138, 1900, 5353, 5355, 3702];

const SUBNET_BROADCAST: Ipv4Addr = Ipv4Addr::new(10, 213, 255, 255);
/// Where Minecraft announces a world that is "open to LAN".
pub const MINECRAFT: (Ipv4Addr, u16) = (Ipv4Addr::new(224, 0, 2, 60), 4445);
/// UDP ports on which a server announces itself by broadcast while the player's game listens. Games whose players
/// ask by broadcast need no entry, because answers to that are allowed.
pub const ANNOUNCEMENTS: [(u16, &str); 3] = [
    (6112, "Warcraft III"),
    (8888, "Terraria"),
    (47777, "games with Unity's network discovery"),
];

const BROADCAST_ANSWERS: Duration = Duration::from_secs(30);
const PING_ANSWERS: Duration = Duration::from_secs(30);
const UDP_ANSWERS: Duration = Duration::from_secs(120);
const TCP_ANSWERS: Duration = Duration::from_secs(3600);
const TCP_CLOSING: Duration = Duration::from_secs(120);
const FRAGMENTS: Duration = Duration::from_secs(30);
/// After a port was closed, its program must have been silent for so long before what it sends opens a way again.
const AFTER_CLOSING: Duration = Duration::from_secs(120);
/// Longer than any deadline that matters, and short enough to add to any `Instant`.
const FAR: Duration = Duration::from_secs(366 * 86_400);

const MAX_FLOWS_PER_PEER: usize = 4096;
const MAX_BROADCASTS: usize = 256;
const MAX_FRAGMENTED_PER_PEER: usize = 64;
/// Later parts that arrived before their first part, for a moment.
const MAX_HELD_PER_PEER: usize = 32;
const HOLD: Duration = Duration::from_secs(1);
pub const MAX_HOSTED: usize = 256;
const MAX_CLOSED: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drop {
    NotAMember,
    NoLanRoom,
    Ipv6,
    Malformed,
    IpOptions,
    WrongSource,
    WrongDestination,
    Fragment,
    HeldFragment,
    Protocol,
    ClosedPort,
    NeverOpen,
    NoisyBroadcast,
    OwnTunnel,
    NotConnected,
    TooLarge,
    QueueFull,
    RefusedConnection,
}

impl Drop {
    pub fn name(self) -> &'static str {
        match self {
            Drop::NotAMember => "not_a_member",
            Drop::NoLanRoom => "no_lan_room",
            Drop::Ipv6 => "ipv6",
            Drop::Malformed => "malformed",
            Drop::IpOptions => "ip_options",
            Drop::WrongSource => "wrong_source",
            Drop::WrongDestination => "wrong_destination",
            Drop::Fragment => "fragment",
            Drop::HeldFragment => "held_fragment",
            Drop::Protocol => "protocol",
            Drop::ClosedPort => "closed_port",
            Drop::NeverOpen => "never_open",
            Drop::NoisyBroadcast => "noisy_broadcast",
            Drop::OwnTunnel => "own_tunnel",
            Drop::NotConnected => "not_connected",
            Drop::TooLarge => "too_large",
            Drop::QueueFull => "queue_full",
            Drop::RefusedConnection => "refused_connection",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Peer(Id),
    /// The members of the LAN room, for a broadcast.
    Peers(Vec<Id>),
    /// Our own name server, by UDP or TCP on port 53.
    NameServer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "proto", content = "port", rename_all = "lowercase")]
pub enum Port {
    Tcp(u16),
    Udp(u16),
    /// Extension of the contract: answer pings.
    Ping,
}

/// A port that is open to the members of one room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hosted {
    pub room: Id,
    #[serde(flatten)]
    pub port: Port,
    /// Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires: Option<u64>,
}

/// The same moment on both clocks: documents expire by the one, the filter measures with the other.
#[derive(Debug, Clone, Copy)]
pub struct Moment {
    pub unix: u64,
    pub instant: Instant,
}

impl Moment {
    fn at(self, unix: u64) -> Instant {
        self.instant + Duration::from_secs(unix.saturating_sub(self.unix)).min(FAR)
    }
}

/// Something we sent, whose answers may come back. For a ping, `ours` is its identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Flow {
    Tcp { ours: u16, theirs: u16 },
    Udp { ours: u16, theirs: u16 },
    Ping { ours: u16 },
}

struct Peer {
    /// On this device.
    ip: Ipv4Addr,
    /// In packets between the two devices.
    home: Ipv4Addr,
    /// The rooms through which it is permitted, and until when.
    rooms: HashMap<Id, Instant>,
    /// The value says whether a TCP connection is closing.
    flows: Table<Flow, bool>,
    fragments_in: Table<FragmentKey, usize>,
    held: Vec<(Instant, Vec<u8>)>,
}

impl Peer {
    fn shares(&self, room: &Id, now: Instant) -> bool {
        self.rooms.get(room).is_some_and(|until| now < *until)
    }

    fn is_permitted(&self, now: Instant) -> bool {
        self.rooms.values().any(|until| now < *until)
    }
}

/// Destination, protocol and identification; the source is fixed for each table.
type FragmentKey = (Ipv4Addr, u8, u16);

/// Refuses everything until it is told who is permitted.
#[derive(Default)]
pub struct Filter {
    ip: Option<Ipv4Addr>,
    peers: HashMap<Id, Peer>,
    by_ip: HashMap<Ipv4Addr, Id>,
    ports: Ports,
    lan_room: Option<Id>,
    find_lan_games: bool,
    /// Our own UDP ports: iroh's traffic must not enter the tunnel that it carries.
    pub tunnel_ports: Vec<u16>,
    /// (our port, their port, room) of broadcasts we sent.
    broadcasts: Table<(u16, u16, Id), ()>,
    fragments_out: Table<FragmentKey, usize>,
}

/// The hosted ports.
#[derive(Default)]
struct Ports {
    /// For which rooms, and when each ends.
    open: HashMap<Port, HashMap<Id, Instant>>,
    /// Those of servers that may be running still.
    closed: Table<Port, ()>,
}

impl Ports {
    fn are_open_to(&self, peer: &Peer, port: Port, now: Instant) -> bool {
        let Some(rooms) = self.open.get(&port) else {
            return false;
        };
        let open = |room: &Id| rooms.get(room).is_some_and(|until| now < *until);
        peer.rooms.iter().any(|(room, until)| now < *until && open(room))
    }

    /// Whether this port of ours is a server's, for any room, now or since a moment ago. Then only `are_open_to`
    /// decides who reaches it: the server's own packets must not open a way for somebody of another room, or for
    /// somebody who was removed.
    fn is_of_server(&self, port: Port, now: Instant) -> bool {
        self.open.contains_key(&port) || self.closed.get(&port, now).is_some()
    }

    fn note_sent(&mut self, port: Port, now: Instant) {
        if self.closed.get(&port, now).is_some() {
            self.closed.insert(port, (), now + AFTER_CLOSING, now, MAX_CLOSED);
        }
    }
}

impl Filter {
    pub fn new() -> Self {
        Filter::default()
    }

    /// Replaces who is permitted. Each permission ends by itself when its room's member list expires.
    pub fn set_access(&mut self, access: &Access, now: Moment) {
        let mut old = std::mem::take(&mut self.peers);
        if self.ip != Some(access.ip) {
            old.clear();
        }
        self.ip = Some(access.ip);
        self.by_ip = access.peers.iter().map(|(id, p)| (p.ip, *id)).collect();
        for (id, new) in &access.peers {
            let known = old.remove(id).filter(|p| p.ip == new.ip);
            let known = known.map(|p| (p.flows, p.fragments_in, p.held));
            let (flows, fragments_in, held) = known.unwrap_or_default();
            let peer = Peer {
                ip: new.ip,
                home: home(id),
                rooms: new.rooms.iter().map(|(room, t)| (*room, now.at(*t))).collect(),
                flows,
                fragments_in,
                held,
            };
            self.peers.insert(*id, peer);
        }
    }

    /// Replaces the open ports. On an error nothing has changed.
    pub fn set_hosted(&mut self, hosted: &[Hosted], now: Moment) -> Checked<()> {
        if hosted.len() > MAX_HOSTED {
            return Err(Refused::Limit);
        }
        for h in hosted {
            if let Port::Tcp(port) | Port::Udp(port) = h.port
                && (port == 0 || NEVER_OPEN.contains(&port))
            {
                return Err(Refused::NeverOpen);
            }
        }
        let until = |h: &Hosted| now.at(h.expires.unwrap_or(u64::MAX));
        let mut new: HashMap<Port, HashMap<Id, Instant>> = HashMap::new();
        for h in hosted {
            new.entry(h.port).or_default().insert(h.room, until(h));
        }
        for port in std::mem::replace(&mut self.ports.open, new).into_keys() {
            if !self.ports.open.contains_key(&port) {
                let until = now.instant + AFTER_CLOSING;
                self.ports.closed.insert(port, (), until, now.instant, MAX_CLOSED);
            }
        }
        Ok(())
    }

    /// The room that gets our broadcasts; `Rooms::lan_room` chooses it.
    pub fn set_lan_room(&mut self, room: Option<Id>) {
        self.lan_room = room;
    }

    /// Whether announcements of games by the LAN room's members come in, although nothing is hosted for them.
    pub fn set_find_lan_games(&mut self, on: bool) {
        self.find_lan_games = on;
    }

    /// Whether this device may talk to us now.
    pub fn permits(&self, id: &Id, now: Instant) -> bool {
        self.peers.get(id).is_some_and(|p| p.is_permitted(now))
    }

    /// Decides about a packet of our system, and makes it ready for the way to the target.
    pub fn leave(&mut self, packet: &mut [u8], now: Instant) -> Result<Target, Drop> {
        let target = self.outbound(packet, now)?;
        if let Target::Peer(id) = &target
            && let Some(peer) = self.peers.get(id)
        {
            readdress(packet, End::Destination, peer.home)?;
        }
        Ok(target)
    }

    /// Decides about a packet from the way, which arrived over the connection of `id`, and makes it ready for our
    /// system. What `released` gives is ready too.
    pub fn enter(&mut self, id: &Id, packet: &mut [u8], now: Instant) -> Result<(), Drop> {
        let peer = self.peers.get(id).ok_or(Drop::NotAMember)?;
        if !peer.is_permitted(now) {
            return Err(Drop::NotAMember);
        }
        // Before the address that it claims is replaced by the one that it has here.
        if Packet::parse(packet)?.source != peer.home {
            return Err(Drop::WrongSource);
        }
        readdress(packet, End::Source, peer.ip)?;
        self.inbound(id, packet, now)
    }

    /// Decides about a packet of our system, with the addresses of this device.
    pub fn outbound(&mut self, packet: &[u8], now: Instant) -> Result<Target, Drop> {
        let my_ip = self.ip.ok_or(Drop::NotAMember)?;
        let p = Packet::parse(packet)?;
        if p.source != my_ip {
            return Err(Drop::WrongSource);
        }
        if p.offset == 0
            && let Some(port) = p.transport().ok().and_then(Transport::our_port)
        {
            self.ports.note_sent(port, now);
        }
        if p.destination == NAME_SERVER {
            let whole = p.offset == 0 && !p.more_fragments;
            return match p.transport()? {
                Transport::Tcp { to: 53, .. } | Transport::Udp { to: 53, .. } if whole => {
                    Ok(Target::NameServer)
                }
                _ => Err(Drop::WrongDestination),
            };
        }
        if is_broadcast(p.destination) || p.destination == MINECRAFT.0 {
            return self.outbound_to_all(&p, now);
        }

        let id = *self.by_ip.get(&p.destination).ok_or(Drop::WrongDestination)?;
        let peer = self.peers.get_mut(&id).ok_or(Drop::NotAMember)?;
        if !peer.is_permitted(now) {
            return Err(Drop::NotAMember);
        }
        if p.offset > 0 {
            p.follows(&self.fragments_out, now)?;
            return Ok(Target::Peer(id));
        }
        let transport = p.transport()?;
        let server = transport
            .our_port()
            .is_some_and(|port| self.ports.is_of_server(port, now));
        let flows = &mut peer.flows;
        match transport {
            Transport::Udp { from, .. } if self.tunnel_ports.contains(&from) => {
                return Err(Drop::OwnTunnel);
            }
            // No honest member answers there. Windows would show a dishonest one who is logged in.
            Transport::Tcp { to, .. } | Transport::Udp { to, .. } if NEVER_OPEN.contains(&to) => {
                return Err(Drop::NeverOpen);
            }
            Transport::Tcp { .. } | Transport::Udp { .. } if server => {}
            Transport::Tcp { from, to, tcp } => {
                let flow = Flow::Tcp {
                    ours: from,
                    theirs: to,
                };
                let known = flows.get(&flow, now).copied();
                // With ACK, a SYN accepts a connection of theirs.
                let starts = tcp.syn && !tcp.ack;
                if tcp.rst {
                    flows.remove(&flow);
                } else if starts || known.is_some() {
                    let closing = !starts && (tcp.fin || known == Some(true));
                    let time = if closing { TCP_CLOSING } else { TCP_ANSWERS };
                    flows.insert(flow, closing, now + time, now, MAX_FLOWS_PER_PEER);
                }
            }
            Transport::Udp { from, to } => {
                let flow = Flow::Udp {
                    ours: from,
                    theirs: to,
                };
                flows.insert(flow, false, now + UDP_ANSWERS, now, MAX_FLOWS_PER_PEER);
            }
            Transport::PingRequest { id: ours } => {
                let until = now + PING_ANSWERS;
                flows.insert(Flow::Ping { ours }, false, until, now, MAX_FLOWS_PER_PEER);
            }
            Transport::PingReply { .. } => {}
        }
        p.remember(&mut self.fragments_out, now);
        Ok(Target::Peer(id))
    }

    /// A broadcast or a multicast, which goes to the LAN room only.
    fn outbound_to_all(&mut self, p: &Packet, now: Instant) -> Result<Target, Drop> {
        let room = self.lan_room.ok_or(Drop::NoLanRoom)?;
        let members = self.peers.iter().filter(|(_, peer)| peer.shares(&room, now));
        let target = Target::Peers(members.map(|(id, _)| *id).collect());
        if p.offset > 0 {
            p.follows(&self.fragments_out, now)?;
            return Ok(target);
        }
        let Transport::Udp { from, to } = p.transport()? else {
            return Err(Drop::Protocol);
        };
        if self.tunnel_ports.contains(&from) {
            return Err(Drop::OwnTunnel);
        }
        if !is_broadcast(p.destination) {
            // An announcement, to which nobody answers directly.
            if to != MINECRAFT.1 {
                return Err(Drop::WrongDestination);
            }
        } else if NO_BROADCAST.contains(&to) {
            return Err(Drop::NoisyBroadcast);
        } else if NEVER_OPEN.contains(&to) {
            return Err(Drop::NeverOpen);
        } else if !self.ports.is_of_server(Port::Udp(from), now) {
            let until = now + BROADCAST_ANSWERS;
            self.broadcasts
                .insert((from, to, room), (), until, now, MAX_BROADCASTS);
        }
        p.remember(&mut self.fragments_out, now);
        Ok(target)
    }

    /// Decides about a packet that arrived over the connection of `id`, which iroh has proved, with the addresses of
    /// this device.
    pub fn inbound(&mut self, id: &Id, packet: &[u8], now: Instant) -> Result<(), Drop> {
        let my_ip = self.ip.ok_or(Drop::NotAMember)?;
        let peer = self.peers.get_mut(id).ok_or(Drop::NotAMember)?;
        if !peer.is_permitted(now) {
            return Err(Drop::NotAMember);
        }
        let p = Packet::parse(packet)?;
        if p.source != peer.ip {
            return Err(Drop::WrongSource);
        }
        let from_lan_room = self.lan_room.is_some_and(|room| peer.shares(&room, now));
        let finds_games = self.find_lan_games && from_lan_room;
        let broadcast = is_broadcast(p.destination);
        let multicast = p.destination == MINECRAFT.0 && finds_games;
        if p.destination != my_ip && !broadcast && !multicast {
            return Err(Drop::WrongDestination);
        }
        if p.offset > 0 {
            let result = p.follows(&peer.fragments_in, now);
            let first_is_known = peer.fragments_in.get(&p.fragment_key(), now).is_some();
            if result.is_err() && !first_is_known {
                peer.held.retain(|(until, _)| *until > now);
                if peer.held.len() < MAX_HELD_PER_PEER {
                    peer.held.push((now + HOLD, packet.to_vec()));
                    return Err(Drop::HeldFragment);
                }
            }
            return result;
        }

        let transport = p.transport()?;
        let to_us = !broadcast && !multicast;
        let is_open = |port: Port| self.ports.are_open_to(peer, port, now);
        let answers = |port: Port, flow: Flow| {
            to_us && !self.ports.is_of_server(port, now) && peer.flows.get(&flow, now).is_some()
        };
        let allowed = match transport {
            Transport::Tcp { to, .. } | Transport::Udp { to, .. } if NEVER_OPEN.contains(&to) => {
                return Err(Drop::NeverOpen);
            }
            Transport::Udp { to, .. } if self.tunnel_ports.contains(&to) => {
                return Err(Drop::OwnTunnel);
            }
            Transport::Udp { to, .. } if multicast => to == MINECRAFT.1,
            Transport::Tcp { .. } | Transport::PingRequest { .. } | Transport::PingReply { .. } if !to_us => {
                return Err(Drop::Protocol);
            }
            Transport::Tcp { from, to, tcp } => {
                let flow = Flow::Tcp {
                    ours: to,
                    theirs: from,
                };
                // A lone SYN starts something new, so it is never an answer.
                is_open(Port::Tcp(to)) || ((!tcp.syn || tcp.ack) && answers(Port::Tcp(to), flow))
            }
            Transport::Udp { to, .. } if broadcast => {
                let announced = finds_games && ANNOUNCEMENTS.iter().any(|(port, _)| *port == to);
                is_open(Port::Udp(to)) || announced
            }
            Transport::Udp { from, to } => {
                let flow = Flow::Udp {
                    ours: to,
                    theirs: from,
                };
                let mut rooms = peer.rooms.iter().filter(|(_, until)| now < **until);
                let mut answers_broadcast =
                    || rooms.any(|(room, _)| self.broadcasts.get(&(to, from, *room), now).is_some());
                is_open(Port::Udp(to))
                    || answers(Port::Udp(to), flow)
                    || (!self.ports.is_of_server(Port::Udp(to), now) && answers_broadcast())
            }
            Transport::PingRequest { .. } => is_open(Port::Ping),
            Transport::PingReply { id } => peer.flows.get(&Flow::Ping { ours: id }, now).is_some(),
        };
        if !allowed {
            return Err(Drop::ClosedPort);
        }
        p.remember(&mut peer.fragments_in, now);
        Ok(())
    }

    /// Parts of packets that arrived before their first part and are allowed since. Ask after each fragment that
    /// `inbound` allowed.
    pub fn released(&mut self, id: &Id, now: Instant) -> Vec<Vec<u8>> {
        let Some(peer) = self
            .peers
            .get_mut(id)
            .filter(|p| !p.held.is_empty() && p.is_permitted(now))
        else {
            return Vec::new();
        };
        let known = &peer.fragments_in;
        let follows = |packet: &[u8]| Packet::parse(packet).is_ok_and(|p| p.follows(known, now).is_ok());
        peer.held.retain(|(until, _)| *until > now);
        let (released, held) = std::mem::take(&mut peer.held)
            .into_iter()
            .partition(|(_, packet)| follows(packet));
        peer.held = held;
        released
            .into_iter()
            .map(|(_, packet): (Instant, _)| packet)
            .collect()
    }
}

/// Whether this is part of a fragmented packet.
pub fn is_fragment(packet: &[u8]) -> bool {
    packet.len() > 7 && (packet[6] & 0x3f != 0 || packet[7] != 0)
}

fn is_broadcast(ip: Ipv4Addr) -> bool {
    ip.is_broadcast() || ip == SUBNET_BROADCAST
}

#[derive(Clone, Copy)]
struct TcpFlags {
    syn: bool,
    ack: bool,
    fin: bool,
    rst: bool,
}

#[derive(Clone, Copy)]
enum Transport {
    Tcp { from: u16, to: u16, tcp: TcpFlags },
    Udp { from: u16, to: u16 },
    PingRequest { id: u16 },
    PingReply { id: u16 },
}

impl Transport {
    /// Of a packet that we send.
    fn our_port(self) -> Option<Port> {
        match self {
            Transport::Tcp { from, .. } => Some(Port::Tcp(from)),
            Transport::Udp { from, .. } => Some(Port::Udp(from)),
            _ => None,
        }
    }
}

struct Packet<'a> {
    source: Ipv4Addr,
    destination: Ipv4Addr,
    protocol: IpNumber,
    identification: u16,
    /// In bytes.
    offset: usize,
    more_fragments: bool,
    payload: &'a [u8],
}

impl<'a> Packet<'a> {
    fn parse(packet: &'a [u8]) -> Result<Self, Drop> {
        if packet.first().is_some_and(|b| b >> 4 == 6) {
            return Err(Drop::Ipv6);
        }
        let header = Ipv4HeaderSlice::from_slice(packet).map_err(|_| Drop::Malformed)?;
        if header.ihl() != 5 {
            return Err(Drop::IpOptions);
        }
        let payload = &packet[header.slice().len()..];
        let offset = usize::from(header.fragments_offset().value()) * 8;
        let more_fragments = header.more_fragments();
        if usize::from(header.total_len()) != packet.len()
            || (more_fragments && (payload.is_empty() || !payload.len().is_multiple_of(8)))
            || offset + packet.len() > usize::from(u16::MAX)
        {
            return Err(Drop::Malformed);
        }
        Ok(Packet {
            source: header.source_addr(),
            destination: header.destination_addr(),
            protocol: header.protocol(),
            identification: header.identification(),
            offset,
            more_fragments,
            payload,
        })
    }

    /// Reads the transport header, which must be whole even in a first fragment.
    fn transport(&self) -> Result<Transport, Drop> {
        let word = |at: usize| u16::from_be_bytes([self.payload[at], self.payload[at + 1]]);
        match self.protocol {
            IpNumber::TCP => {
                let h = TcpHeaderSlice::from_slice(self.payload).map_err(|_| Drop::Malformed)?;
                let tcp = TcpFlags {
                    syn: h.syn(),
                    ack: h.ack(),
                    fin: h.fin(),
                    rst: h.rst(),
                };
                Ok(Transport::Tcp {
                    from: h.source_port(),
                    to: h.destination_port(),
                    tcp,
                })
            }
            IpNumber::UDP => {
                if self.payload.len() < 8 {
                    return Err(Drop::Malformed);
                }
                let length = usize::from(word(4));
                let fits = if self.more_fragments {
                    length > self.payload.len()
                } else {
                    length == self.payload.len()
                };
                if !fits {
                    return Err(Drop::Malformed);
                }
                Ok(Transport::Udp {
                    from: word(0),
                    to: word(2),
                })
            }
            IpNumber::ICMP => {
                if self.payload.len() < 8 {
                    return Err(Drop::Malformed);
                }
                match (self.payload[0], self.payload[1]) {
                    (8, 0) => Ok(Transport::PingRequest { id: word(4) }),
                    (0, 0) => Ok(Transport::PingReply { id: word(4) }),
                    _ => Err(Drop::Protocol),
                }
            }
            _ => Err(Drop::Protocol),
        }
    }

    fn fragment_key(&self) -> FragmentKey {
        (self.destination, self.protocol.0, self.identification)
    }

    /// Notes that the first part of a fragmented packet was allowed.
    fn remember(&self, table: &mut Table<FragmentKey, usize>, now: Instant) {
        if self.more_fragments {
            table.insert(
                self.fragment_key(),
                self.payload.len(),
                now + FRAGMENTS,
                now,
                MAX_FRAGMENTED_PER_PEER,
            );
        }
    }

    /// A later part passes only after its first part, and only if it does not overlap that part, because
    /// it could otherwise replace the header that was checked.
    fn follows(&self, table: &Table<FragmentKey, usize>, now: Instant) -> Result<(), Drop> {
        match table.get(&self.fragment_key(), now) {
            Some(first_length) if self.offset >= *first_length => Ok(()),
            _ => Err(Drop::Fragment),
        }
    }
}

/// A map whose entries expire and whose size is bounded: when full, those that expire first go,
/// several at once so that a flood does not cost a search for each packet.
struct Table<K, V>(HashMap<K, (Instant, V)>);

impl<K, V> Default for Table<K, V> {
    fn default() -> Self {
        Table(HashMap::new())
    }
}

impl<K: Copy + Eq + Hash, V> Table<K, V> {
    fn insert(&mut self, key: K, value: V, until: Instant, now: Instant, limit: usize) {
        if self.0.len() >= limit && !self.0.contains_key(&key) {
            self.0.retain(|_, (until, _)| *until > now);
            if self.0.len() >= limit {
                let mut ends: Vec<(Instant, K)> = self.0.iter().map(|(k, v)| (v.0, *k)).collect();
                let (first, _, _) = ends.select_nth_unstable_by_key(limit / 8, |(until, _)| *until);
                for (_, key) in first {
                    self.0.remove(key);
                }
            }
        }
        self.0.insert(key, (until, value));
    }

    fn get(&self, key: &K, now: Instant) -> Option<&V> {
        self.0.get(key).filter(|(until, _)| *until > now).map(|(_, v)| v)
    }

    fn remove(&mut self, key: &K) {
        self.0.remove(key);
    }
}
