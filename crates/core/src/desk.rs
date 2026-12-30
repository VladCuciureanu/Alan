//! The front desk: which address may be one, how it proves its key, and what both sides compute alike.

use std::net::IpAddr;

use data_encoding::HEXLOWER;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Id, Refused, Result, Secret, keys::hex};

/// Where a room's documents are kept.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Desk {
    /// Its key.
    pub id: Id,
    /// Such as `https://alan.example`.
    pub address: String,
}

/// Names that lead into the user's own network or to this PC.
const NEAR: [&str; 6] = ["localhost", "local", "internal", "lan", "home.arpa", "alan"];

/// `https://`, a host name of at least two labels, and optionally a port.
pub fn check_address(address: &str) -> Result<()> {
    let good = || {
        let (host, port) = split(address.strip_prefix("https://")?)?;
        let labels: Vec<&str> = host.split('.').collect();
        let label = |l: &&str| {
            (1..=63).contains(&l.len())
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        // Programs also read `1.2.3` or `0x7f.1` as an IP address; no top-level domain starts with a digit.
        let top_is_a_name = labels.last()?.starts_with(|c: char| c.is_ascii_lowercase());
        let near = |n: &&str| host == *n || host.ends_with(&format!(".{n}"));
        let good = host.len() <= 253
            && labels.len() >= 2
            && labels.iter().all(label)
            && top_is_a_name
            && !NEAR.iter().any(near)
            && port != Some(0);
        good.then_some(())
    };
    good().ok_or(Refused::BadDesk)
}

/// `http://127.0.0.1:<port>`: a front desk on this PC, for tests.
pub fn is_on_this_pc(address: &str) -> bool {
    let port = address.strip_prefix("http://127.0.0.1:");
    port.is_some_and(|p| is_port(p) && p != "0")
}

fn is_port(text: &str) -> bool {
    text.bytes().all(|b| b.is_ascii_digit()) && !text.starts_with('0') && text.parse::<u16>().is_ok()
}

fn split(rest: &str) -> Option<(&str, Option<u16>)> {
    match rest.split_once(':') {
        Some((host, port)) if is_port(port) => Some((host, port.parse().ok())),
        Some(_) => None,
        None => Some((rest, None)),
    }
}

/// Whether an address belongs to the internet, and not to this PC, a network at home, or a special use.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(a == 0
                || a >= 224
                || ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (b == 18 || b == 19))
                || (a == 192 && b == 0 && c == 0)
                || (a == 192 && b == 88 && c == 99)
                || ip.is_documentation())
        }
        IpAddr::V6(ip) => {
            let s = ip.segments();
            // What stands for an IPv4 address is as public as that one: mapped, NAT64, and 6to4.
            let inside = |high: u16, low: u16| {
                let [a, b] = high.to_be_bytes();
                let [c, d] = low.to_be_bytes();
                is_public(IpAddr::from([a, b, c, d]))
            };
            match s {
                [0, 0, 0, 0, 0, 0xffff, high, low] | [0x64, 0xff9b, 0, 0, 0, 0, high, low] => {
                    inside(high, low)
                }
                [0x2002, high, low, ..] => inside(high, low),
                // Teredo and other special uses, and documentation.
                [0x2001, second, ..] => second >= 0x200 && second != 0xdb8,
                [first, ..] => first & 0xe000 == 0x2000 && first != 0x3fff,
            }
        }
    }
}

fn hello_text(device: &Id, nonce: &[u8; 16]) -> Vec<u8> {
    [b"alan/v3/desk\0", &device.as_bytes()[..], nonce].concat()
}

/// Checks that who answers has the key of the front desk. `nonce` is that of the request.
pub fn check_hello(desk: &Id, device: &Id, nonce: &[u8; 16], signature: &str) -> Result<()> {
    let signature = hex(signature).ok_or(Refused::BadSignature)?;
    desk.verify(&hello_text(device, nonce), &signature)
}

/// As a front desk signs it, for tests.
pub fn hello(desk: &Secret, device: &Id, nonce: &[u8; 16]) -> String {
    HEXLOWER.encode(&desk.sign(&hello_text(device, nonce)))
}

/// Shows a front desk that `device` acts for whoever has the key of the room.
pub fn restore_proof(room: &Secret, device: &Id) -> String {
    HEXLOWER.encode(&room.sign(&[b"alan/v3/restore\0", &device.as_bytes()[..]].concat()))
}

fn proof(key: &Secret, domain: &[u8], desk: &Id, whom: &Id) -> String {
    HEXLOWER.encode(&key.sign(&[domain, desk.as_bytes(), whom.as_bytes()].concat()))
}

/// Shows this front desk, and no other, that `device` has the key of a pass.
pub fn pass_proof(pass: &Secret, desk: &Id, device: &Id) -> String {
    proof(pass, b"alan/v3/pass\0", desk, device)
}

/// Shows a front desk without an owner that `device` has the setup link.
pub fn setup_proof(setup: &Secret, desk: &Id, device: &Id) -> String {
    proof(setup, b"alan/v3/setup\0", desk, device)
}

/// Makes `owner` the owner key of a front desk that has none.
pub fn new_owner_proof(setup: &Secret, desk: &Id, owner: &Id) -> String {
    proof(setup, b"alan/v3/new-owner\0", desk, owner)
}

/// Shows a front desk that `device` acts for whoever has its owner key.
pub fn owner_proof(owner: &Secret, desk: &Id, device: &Id) -> String {
    proof(owner, b"alan/v3/owner\0", desk, device)
}

/// Names a set of open invites, each with the device that joined with it.
pub fn open_hash(invites: impl IntoIterator<Item = (Id, Option<Id>)>) -> Id {
    let mut all: Vec<_> = invites.into_iter().collect();
    all.sort();
    let mut hash = Sha256::new().chain_update(b"alan/v3/open\0");
    for (invite, joined) in all {
        hash.update(invite.as_bytes());
        hash.update(joined.unwrap_or(Id::from_bytes([0; 32])).as_bytes());
    }
    Id::from_bytes(hash.finalize().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_invite_leads_to_no_address_at_home() {
        for good in ["https://alan.example", "https://a-b.alan.example:8443"] {
            assert_eq!(check_address(good), Ok(()), "{good}");
        }
        for bad in [
            "http://alan.example",
            "https://alan.example/",
            "https://alan.example/sub",
            "https://user@alan.example",
            "https://Alan.example",
            "https://alan.example:0",
            "https://alan.example:+80",
            "https://alan.example:70000",
            "https://alan.example.",
            "https://router",
            "https://localhost",
            "https://a.localhost",
            "https://nas.local",
            "https://nas.home.arpa",
            "https://game.treehouse.alan",
            "https://metadata.google.internal",
            "https://127.0.0.1",
            "https://192.168.1.1",
            "https://10.1",
            "https://a.0x7f",
            "https://[::1]",
            "https://xn--.-",
            "https://ex\u{e4}mple.org",
            "http://127.0.0.1:8791",
            "",
        ] {
            assert_eq!(check_address(bad), Err(Refused::BadDesk), "{bad}");
        }
        assert!(is_on_this_pc("http://127.0.0.1:8791"));
        for other in [
            "http://127.0.0.1",
            "http://127.0.0.1:0",
            "http://127.0.0.1:80/",
            "http://127.0.0.2:80",
        ] {
            assert!(!is_on_this_pc(other), "{other}");
        }
    }

    #[test]
    fn only_addresses_of_the_internet_are_public() {
        let public = |ip: &str| is_public(ip.parse().unwrap());
        for good in [
            "1.1.1.1",
            "104.16.0.1",
            "2606:4700::1",
            "::ffff:1.1.1.1",
            "64:ff9b::101:101",
        ] {
            assert!(public(good), "{good}");
        }
        for bad in [
            "0.0.0.0",
            "10.213.1.1",
            "127.0.0.1",
            "169.254.169.254",
            "172.16.0.1",
            "192.168.1.1",
            "100.64.0.1",
            "198.18.0.1",
            "192.0.0.1",
            "192.0.2.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "fe80::1",
            "fc00::1",
            "ff02::1",
            "::ffff:192.168.1.1",
            "64:ff9b::a00:1",
            "2002:c0a8:101::1",
            "2001::1",
            "2001:db8::1",
            "::7f00:1",
        ] {
            assert!(!public(bad), "{bad}");
        }
    }
}
