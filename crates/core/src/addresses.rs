//! Which device has which address. Nobody gives them out: a device's addresses follow from its key, and a small number
//! says which of them counts. Between rooms that know nothing of each other, this device settles who has which here.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Id;

/// The addresses that a third and a fourth part of 1 to 254 give.
const PARTS: u32 = 254;

/// The `n`th address of a device, in 10.213.0.0/16 without the reserved ones.
pub fn address(device: &Id, n: u8) -> Ipv4Addr {
    let text = [b"alan/v1/address\0", device.as_bytes().as_slice(), &[n]].concat();
    let hash = Sha256::digest(text);
    let number = u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]]) % (PARTS * PARTS);
    let part = |n: u32| 1 + (n % PARTS) as u8;
    Ipv4Addr::new(10, 213, part(number / PARTS), part(number))
}

/// The address that a device has for itself, and that packets carry between two devices, whatever others call it.
pub fn home(device: &Id) -> Ipv4Addr {
    address(device, 0)
}

fn all_of(device: &Id) -> impl Iterator<Item = Ipv4Addr> {
    (0..=u8::MAX).map(|n| address(device, n))
}

/// The first number whose address is not taken.
pub(crate) fn first_free(device: &Id, taken: &BTreeSet<Ipv4Addr>) -> Option<u8> {
    (0..=u8::MAX).find(|n| !taken.contains(&address(device, *n)))
}

/// A device in a room, and its address there.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Entry {
    pub id: Id,
    pub ip: Ipv4Addr,
    /// In the signed list, and not only joined.
    pub listed: bool,
}

/// Under which address each other device is known here. Whoever has one keeps it while in any room.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Addresses(BTreeMap<Id, Place>);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Place {
    ip: Ipv4Addr,
    listed: bool,
}

impl Addresses {
    pub fn get(&self, id: &Id) -> Option<Ipv4Addr> {
        self.0.get(id).map(|p| p.ip)
    }

    /// Whether everybody has an address of their own that follows from their key.
    pub fn are_sound(&self, mine: Ipv4Addr) -> bool {
        let mut taken = BTreeSet::from([mine]);
        self.0
            .iter()
            .all(|(id, p)| taken.insert(p.ip) && all_of(id).any(|ip| ip == p.ip))
    }

    /// Forgets who is in no room any more and gives the new ones an address: that of their room, or if somebody has
    /// it already, the next one of their own that is free. Returns those who did not get that of their room.
    ///
    /// Who has only joined can still get another one in the signed list, and takes that.
    pub fn settle(&mut self, mine: Ipv4Addr, entries: &[Entry]) -> Vec<(Id, Ipv4Addr)> {
        let present: BTreeSet<Id> = entries.iter().map(|e| e.id).collect();
        let mut listed = BTreeMap::new();
        for e in entries.iter().filter(|e| e.listed) {
            listed.entry(e.id).or_insert(e.ip);
        }
        self.0.retain(|id, place| {
            let settled = place.listed || listed.get(id).is_none_or(|ip| *ip == place.ip);
            place.listed |= listed.contains_key(id);
            present.contains(id) && settled
        });

        let mut taken: BTreeSet<Ipv4Addr> = self.0.values().map(|p| p.ip).collect();
        taken.insert(mine);
        let (first, then): (Vec<Entry>, Vec<Entry>) = entries
            .iter()
            .filter(|e| !self.0.contains_key(&e.id))
            .partition(|e| e.listed);
        let new = [first, then].concat();
        for Entry { id, ip, listed } in &new {
            if !self.0.contains_key(id) && taken.insert(*ip) {
                let (ip, listed) = (*ip, *listed);
                self.0.insert(*id, Place { ip, listed });
            }
        }
        let mut moved = Vec::new();
        for Entry { id, listed, .. } in new {
            if !self.0.contains_key(&id)
                && let Some(ip) = all_of(&id).find(|ip| taken.insert(*ip))
            {
                self.0.insert(id, Place { ip, listed });
                moved.push((id, ip));
            }
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(n: u32) -> Id {
        let mut bytes = [9; 32];
        bytes[..4].copy_from_slice(&n.to_be_bytes());
        Id::from_bytes(bytes)
    }

    fn entry(id: Id, ip: Ipv4Addr, listed: bool) -> Entry {
        Entry { id, ip, listed }
    }

    const MINE: Ipv4Addr = Ipv4Addr::new(10, 213, 1, 1);

    #[test]
    fn an_address_is_usable_and_spread_out() {
        let mut seen = BTreeSet::new();
        for device in (0..20_000).map(device) {
            for n in [0, 1, 255] {
                let ip = address(&device, n);
                let [a, b, c, d] = ip.octets();
                assert_eq!([a, b], [10, 213]);
                assert!((1..=254).contains(&c) && (1..=254).contains(&d), "{ip}");
                assert_eq!(ip, address(&device, n));
                seen.insert(ip);
            }
        }
        // 60,000 draws hit about 61 % of 64,516.
        assert!((38_000..41_000).contains(&seen.len()), "{}", seen.len());
    }

    /// Whatever joins and leaves, in whatever order: nobody shares an address, and nobody's changes while they stay.
    #[test]
    fn nobody_shares_and_nobody_moves() {
        // Few enough places that they clash all the time.
        let small = |id: &Id| Ipv4Addr::new(10, 213, 1, 1 + id.as_bytes()[3] % 8);
        let mut x = 1u32;
        let mut random = |below: u32| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 8) % below
        };
        let mut table = Addresses::default();
        let mut here: Vec<Entry> = Vec::new();
        for _ in 0..5_000 {
            let id = device(random(40));
            match here.iter().position(|e| e.id == id) {
                Some(at) => drop(here.remove(at)),
                None => here.insert(
                    random(here.len() as u32 + 1) as usize,
                    entry(id, small(&id), true),
                ),
            }
            let before = table.clone();
            table.settle(MINE, &here);
            let ips: BTreeSet<_> = here.iter().map(|e| table.get(&e.id).unwrap()).collect();
            assert_eq!((ips.len(), table.0.len()), (here.len(), here.len()));
            assert!(!ips.contains(&MINE));
            for (id, place) in &before.0 {
                assert!(table.get(id).is_none_or(|ip| ip == place.ip));
            }
            // Again, nothing happens.
            let after = table.clone();
            assert!(table.settle(MINE, &here).is_empty() && table == after);
        }
    }

    #[test]
    fn the_signed_list_decides_between_two_who_joined() {
        let (a, b) = (device(1), device(2));
        let [one, two] = [2, 3].map(|n| Ipv4Addr::new(10, 213, 1, n));
        let settled = |first: [Entry; 2]| {
            let mut table = Addresses::default();
            table.settle(MINE, &first);
            table.settle(MINE, &[entry(a, one, true), entry(b, two, true)]);
            table
        };
        let same = settled([entry(a, one, false), entry(b, two, false)]);
        assert_eq!(same, settled([entry(b, one, false), entry(a, two, false)]));
        assert_eq!((same.get(&a), same.get(&b)), (Some(one), Some(two)));

        // Afterwards no list moves them.
        let mut later = same.clone();
        later.settle(MINE, &[entry(a, two, true), entry(b, one, true)]);
        assert_eq!(later, same);
    }

    #[test]
    fn a_stored_table_is_checked() {
        let (a, b) = (device(1), device(2));
        let table = |of: &[(Id, Ipv4Addr)]| {
            let place = |(id, ip): &(Id, Ipv4Addr)| {
                let (ip, listed) = (*ip, true);
                (*id, Place { ip, listed })
            };
            Addresses(of.iter().map(place).collect())
        };
        assert!(table(&[(a, home(&a)), (b, address(&b, 7))]).are_sound(MINE));
        assert!(!table(&[(a, home(&b))]).are_sound(MINE));
        assert!(!table(&[(a, home(&a))]).are_sound(home(&a)));
    }
}
