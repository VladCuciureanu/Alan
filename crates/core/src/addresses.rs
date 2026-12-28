//! Which device has which address. The control service gives them out and signs that; a device believes only that
//! signature, and among several proven ones the first that it saw.

use std::{collections::BTreeMap, net::Ipv4Addr};

use data_encoding::HEXLOWER;
use serde::{Deserialize, Serialize};

use crate::{Id, Refused, Result, Secret, documents::check_address, keys::hex};

/// The address of one device, as the control service hands it out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    pub ip: Ipv4Addr,
    /// The address key's signature over the device and the address.
    pub ip_sig: String,
}

impl Address {
    /// What the control service does. Here it is for tests.
    pub fn sign(address_key: &Secret, device: &Id, ip: Ipv4Addr) -> Self {
        let ip_sig = HEXLOWER.encode(&address_key.sign(&text(device, ip)));
        Address { ip, ip_sig }
    }

    /// Whether this address is usable at all and was given to this device.
    pub fn check(&self, address_key: &Id, device: &Id) -> Result<()> {
        check_address(self.ip)?;
        check_proof(address_key, device, self.ip, &self.ip_sig)
    }
}

pub(crate) fn check_proof(address_key: &Id, device: &Id, ip: Ipv4Addr, ip_sig: &str) -> Result<()> {
    let signature = hex(ip_sig).ok_or(Refused::AddressNotProven)?;
    let result = address_key.verify(&text(device, ip), &signature);
    result.map_err(|_| Refused::AddressNotProven)
}

fn text(device: &Id, ip: Ipv4Addr) -> Vec<u8> {
    [b"alan/v1/address\0", device.as_bytes().as_slice(), &ip.octets()].concat()
}

/// The addresses that count here: of this device, and of those in one of its rooms. Only proven ones may come in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<(Ipv4Addr, Id)>", into = "Vec<(Ipv4Addr, Id)>")]
pub(crate) struct Addresses {
    by_ip: BTreeMap<Ipv4Addr, Id>,
    by_id: BTreeMap<Id, Ipv4Addr>,
}

impl Addresses {
    pub fn new(id: Id, ip: Ipv4Addr) -> Self {
        vec![(ip, id)].into()
    }

    pub fn holds(&self, id: &Id, ip: Ipv4Addr) -> bool {
        self.by_id.get(id) == Some(&ip)
    }

    /// Whether the address is this device's, now or already before.
    pub fn claim(&mut self, id: Id, ip: Ipv4Addr) -> bool {
        if self.by_ip.contains_key(&ip) || self.by_id.contains_key(&id) {
            return self.holds(&id, ip);
        }
        self.by_id.insert(id, ip);
        self.by_ip.insert(ip, id);
        true
    }

    /// Frees the addresses of all others.
    pub fn keep(&mut self, counts: impl Fn(&Id, Ipv4Addr) -> bool) {
        self.by_ip.retain(|ip, id| counts(id, *ip));
        self.by_id.retain(|id, ip| counts(id, *ip));
    }
}

impl From<Vec<(Ipv4Addr, Id)>> for Addresses {
    fn from(claims: Vec<(Ipv4Addr, Id)>) -> Self {
        Addresses {
            by_ip: claims.iter().copied().collect(),
            by_id: claims.iter().map(|(ip, id)| (*id, *ip)).collect(),
        }
    }
}

impl From<Addresses> for Vec<(Ipv4Addr, Id)> {
    fn from(addresses: Addresses) -> Self {
        addresses.by_ip.into_iter().collect()
    }
}
