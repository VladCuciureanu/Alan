//! The name server for `.alan`.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
};

use crate::{Id, rooms::Rooms};

pub const NAME_SERVER: Ipv4Addr = Ipv4Addr::new(10, 213, 0, 53);
const ZONE: &[u8] = b"alan";
const TTL: u32 = 30;

const NO_ERROR: u8 = 0;
const FORMAT_ERROR: u8 = 1;
const NO_SUCH_NAME: u8 = 3;
const NOT_IMPLEMENTED: u8 = 4;
const REFUSED: u8 = 5;

/// The names that this device may see now, without `.alan`. Make it anew when `Rooms::access` changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names(BTreeMap<String, Ipv4Addr>);

impl Rooms {
    pub fn visible_names(&self, now: u64) -> Names {
        let access = self.access(now);
        let address = |id: &Id, room: &Id| {
            if *id == self.me() {
                let room = self.room(room).filter(|r| r.is_on() && r.is_alive(now))?;
                return self.members(room).iter().find(|m| m.id == *id).map(|m| m.ip);
            }
            let peer = access.peers.get(id)?;
            peer.rooms.contains_key(room).then_some(peer.ip)
        };
        let mut names = BTreeMap::new();
        if let Some(registry) = self.registry() {
            for (name, short) in &registry.content().names {
                address(&short.id, &short.room).map(|ip| names.insert(name.clone(), ip));
            }
        }
        let mut taken = BTreeSet::new();
        for room in self.rooms() {
            let Some(room_name) = room.name() else { continue };
            // A room keeps its name from later ones even while it is switched off.
            if !taken.insert(room_name) {
                continue;
            }
            for (name, entry) in room.names().into_iter().flatten() {
                address(&entry.id, &room.id()).map(|ip| names.insert(format!("{name}.{room_name}"), ip));
            }
        }
        Names(names)
    }
}

impl Names {
    /// Such as `mygame` or `minecraft.treehouse`.
    pub fn iter(&self) -> impl Iterator<Item = (&str, Ipv4Addr)> {
        self.0.iter().map(|(name, ip)| (name.as_str(), *ip))
    }

    /// The answer to a DNS query, of at most 300 bytes. `None` for what is not a query at all. For TCP, the caller
    /// handles the two bytes of length.
    pub fn answer(&self, query: &[u8]) -> Option<Vec<u8>> {
        let header = query.get(..12)?;
        // An answer to an answer could go back and forth for ever.
        if header[2] & 0x80 != 0 {
            return None;
        }
        let opcode = header[2] >> 3 & 15;
        let questions = u16::from_be_bytes([header[4], header[5]]);
        let (code, question, ip) = if opcode != 0 {
            (NOT_IMPLEMENTED, None, None)
        } else if questions != 1 {
            (FORMAT_ERROR, None, None)
        } else {
            match Question::read(&query[12..]) {
                Some(q) => {
                    let (code, ip) = self.look_up(&q);
                    (code, Some(q), ip)
                }
                None => (FORMAT_ERROR, None, None),
            }
        };

        let authoritative = matches!(code, NO_ERROR | NO_SUCH_NAME);
        let recursion_desired = header[2] & 1;
        let mut answer = header[..2].to_vec();
        answer.push(0x80 | opcode << 3 | u8::from(authoritative) << 2 | recursion_desired);
        // "Recursion available" is set because some systems ignore a name server without it.
        answer.push(0x80 | code);
        for count in [question.is_some(), ip.is_some(), false, false] {
            answer.extend(u16::from(count).to_be_bytes());
        }
        if let Some(q) = question {
            answer.extend(q.bytes);
        }
        if let Some(ip) = ip {
            // The name is a pointer to the question; type A, class IN.
            answer.extend([0xc0, 12, 0, 1, 0, 1]);
            answer.extend(TTL.to_be_bytes());
            answer.extend([0, 4]);
            answer.extend(ip.octets());
        }
        Some(answer)
    }

    fn look_up(&self, q: &Question) -> (u8, Option<Ipv4Addr>) {
        const A: u16 = 1;
        const IN: u16 = 1;
        let Some((zone, labels)) = q.labels.split_last() else {
            return (REFUSED, None);
        };
        if !zone.eq_ignore_ascii_case(ZONE) || q.class != IN {
            return (REFUSED, None);
        }
        // A dot inside a label must not pass for one between two.
        let plain = |l: &&[u8]| l.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-');
        if !labels.iter().all(plain) {
            return (NO_SUCH_NAME, None);
        }
        let name = labels.join(&b'.').to_ascii_lowercase();
        let ip = std::str::from_utf8(&name).ok().and_then(|n| self.0.get(n));
        match ip {
            Some(ip) => (NO_ERROR, (q.kind == A).then_some(*ip)),
            None => (NO_SUCH_NAME, None),
        }
    }
}

struct Question<'a> {
    /// As asked, with its upper and lower case, which some systems check in the answer.
    bytes: &'a [u8],
    labels: Vec<&'a [u8]>,
    kind: u16,
    class: u16,
}

impl<'a> Question<'a> {
    /// Refuses compressed names, which a question never needs.
    fn read(data: &'a [u8]) -> Option<Self> {
        let mut labels = Vec::new();
        let mut at = 0;
        loop {
            let length = usize::from(*data.get(at)?);
            at += 1;
            if length == 0 {
                break;
            }
            if length > 63 || at + length > 254 {
                return None;
            }
            labels.push(data.get(at..at + length)?);
            at += length;
        }
        let word = |at: usize| Some(u16::from_be_bytes([*data.get(at)?, *data.get(at + 1)?]));
        Some(Question {
            kind: word(at)?,
            class: word(at + 2)?,
            bytes: &data[..at + 4],
            labels,
        })
    }
}
