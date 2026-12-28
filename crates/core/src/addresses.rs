//! Which device an address belongs to: the first one seen with it, over all rooms.

use std::{collections::BTreeMap, net::Ipv4Addr};

use serde::{Deserialize, Serialize};

use crate::Id;

/// Of the addresses that one room can introduce. Far more than a room has members, and it keeps a room that lists
/// ever new devices from filling the table.
const MAX_PER_ROOM: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<Claim>", into = "Vec<Claim>")]
pub(crate) struct Addresses {
    by_ip: BTreeMap<Ipv4Addr, Claim>,
    by_id: BTreeMap<Id, Ipv4Addr>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Claim {
    ip: Ipv4Addr,
    id: Id,
    /// Where this was first seen; `None` for this device itself.
    room: Option<Id>,
}

impl Addresses {
    pub fn new(id: Id, ip: Ipv4Addr) -> Self {
        vec![Claim { ip, id, room: None }].into()
    }

    pub fn holds(&self, id: &Id, ip: Ipv4Addr) -> bool {
        self.by_id.get(id) == Some(&ip)
    }

    /// Whether the address is this device's, now or already before.
    pub fn claim(&mut self, id: Id, ip: Ipv4Addr, room: Id) -> bool {
        if self.by_ip.contains_key(&ip) || self.by_id.contains_key(&id) {
            return self.holds(&id, ip);
        }
        if self.by_ip.values().filter(|c| c.room == Some(room)).count() >= MAX_PER_ROOM {
            return false;
        }
        self.by_id.insert(id, ip);
        let room = Some(room);
        self.by_ip.insert(ip, Claim { ip, id, room });
        true
    }

    /// Forgets what a room introduced, when this device leaves it. `other` finds another room with the same entry.
    pub fn leave(&mut self, room: &Id, other: impl Fn(&Id, Ipv4Addr) -> Option<Id>) {
        for claim in self.by_ip.values_mut().filter(|c| c.room == Some(*room)) {
            claim.room = other(&claim.id, claim.ip).or(claim.room);
        }
        self.by_ip.retain(|_, c| c.room != Some(*room));
        let by_ip = &self.by_ip;
        self.by_id.retain(|_, ip| by_ip.contains_key(ip));
    }
}

impl From<Vec<Claim>> for Addresses {
    fn from(claims: Vec<Claim>) -> Self {
        Addresses {
            by_ip: claims.iter().map(|c| (c.ip, *c)).collect(),
            by_id: claims.iter().map(|c| (c.id, c.ip)).collect(),
        }
    }
}

impl From<Addresses> for Vec<Claim> {
    fn from(addresses: Addresses) -> Self {
        addresses.by_ip.into_values().collect()
    }
}
