//! The content of every type of document. A room's documents are described in `DESIGN.md`, "Documents".

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    hash::Hash,
    net::Ipv4Addr,
};

use data_encoding::HEXLOWER;
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{Error, MapAccess, Visitor},
};

use crate::{Id, Refused, Result, Secret, addresses::Address, envelope::Payload, keys::hex, text};

/// The largest integer that JavaScript represents exactly.
pub const MAX_NUMBER: u64 = (1 << 53) - 1;
pub const MAX_MEMBERS: usize = 250;
pub const MAX_ADMINS: usize = 50;
pub const MAX_REMOVED: usize = 500;
pub const MAX_CLOSED_INVITES: usize = 1000;
pub const MAX_NAMES: usize = 100;
pub const MAX_RELAYS: usize = 4;
pub const MAX_LABEL: usize = 64;

/// Signed by the Alan key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registry {
    pub version: u64,
    pub creators: Vec<Id>,
    pub banned: Vec<Id>,
    #[serde(deserialize_with = "unique_map")]
    pub names: BTreeMap<String, ShortName>,
}

/// What `<name>.alan` stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortName {
    pub id: Id,
    pub room: Id,
}

/// Signed by the room key, like `Rules`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoomDoc {
    pub room: Id,
    pub version: u64,
    pub created_by: Id,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Who {
    /// Whoever holds the room key.
    Owner,
    Admins,
    Members,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub room: Id,
    pub version: u64,
    pub name: String,
    pub admins: Vec<Id>,
    pub invite: Who,
    pub remove: Who,
    pub names_by: Who,
    pub relays: Vec<String>,
}

/// Signed by the room key or an admin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Members {
    pub room: Id,
    pub version: u64,
    /// The version of the rules it was made under.
    pub rules: u64,
    pub expires: u64,
    pub members: Vec<Member>,
    pub removed: Vec<Id>,
    pub closed_invites: Vec<Id>,
    #[serde(deserialize_with = "unique_map")]
    pub names: BTreeMap<String, NameEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub id: Id,
    pub name: String,
    pub ip: Ipv4Addr,
    pub ip_sig: String,
    /// The only members that this one talks to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<Vec<Id>>,
    /// A server or the like, not somebody's PC. Only for display.
    #[serde(default, skip_serializing_if = "is_false")]
    pub machine: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NameEntry {
    pub id: Id,
}

/// Signed by the room key, or by whoever the rules allow to invite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invite {
    pub room: Id,
    pub invite: Id,
    pub expires: u64,
    pub label: String,
}

/// Signed by the invite's key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Join {
    pub room: Id,
    pub invite: Id,
    pub id: Id,
    pub name: String,
    pub ip: Ipv4Addr,
    pub ip_sig: String,
    /// By the device, over `joining_text`, so that nobody can enter another device.
    pub device_sig: String,
    /// As in `Member`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub machine: bool,
}

impl Payload for Registry {
    const TYPE: &'static str = "registry";

    fn check(&self, _by: &Id) -> Result<()> {
        check_version(self.version)?;
        unique(&self.creators)?;
        unique(&self.banned)?;
        self.names.keys().try_for_each(|n| text::check_name(n))
    }
}

impl Payload for RoomDoc {
    const TYPE: &'static str = "room";

    fn check(&self, by: &Id) -> Result<()> {
        signed_by(&self.room, by)?;
        check_version(self.version)
    }
}

impl Payload for Rules {
    const TYPE: &'static str = "rules";

    fn check(&self, by: &Id) -> Result<()> {
        signed_by(&self.room, by)?;
        check_version(self.version)?;
        text::check_name(&self.name)?;
        at_most(self.admins.len(), MAX_ADMINS)?;
        unique(&self.admins)?;
        if self.remove == Who::Members || self.names_by == Who::Members {
            return Err(Refused::BadRight);
        }
        at_most(self.relays.len(), MAX_RELAYS)?;
        unique(&self.relays)?;
        self.relays.iter().try_for_each(|r| check_relay(r))
    }
}

impl Payload for Members {
    const TYPE: &'static str = "members";

    fn check(&self, _by: &Id) -> Result<()> {
        check_version(self.version)?;
        check_version(self.rules)?;
        check_time(self.expires)?;
        at_most(self.members.len(), MAX_MEMBERS)?;
        at_most(self.removed.len(), MAX_REMOVED)?;
        at_most(self.closed_invites.len(), MAX_CLOSED_INVITES)?;
        at_most(self.names.len(), MAX_NAMES)?;
        for m in &self.members {
            text::check_display_name(&m.name)?;
            check_address(m.ip)?;
            check_form(&m.ip_sig)?;
        }
        let ids = unique(self.members.iter().map(|m| &m.id))?;
        unique(self.members.iter().map(|m| m.ip))?;
        unique(&self.removed)?;
        unique(&self.closed_invites)?;
        if self.removed.iter().any(|id| ids.contains(id)) {
            return Err(Refused::Contradiction);
        }
        for m in &self.members {
            let only = m.only.as_deref().unwrap_or_default();
            unique(only)?;
            if only.iter().any(|id| *id == m.id || !ids.contains(id)) {
                return Err(Refused::NotAMember);
            }
        }
        for (name, entry) in &self.names {
            text::check_name(name)?;
            if !ids.contains(&entry.id) {
                return Err(Refused::NotAMember);
            }
        }
        Ok(())
    }
}

impl Members {
    pub fn get(&self, id: &Id) -> Option<&Member> {
        self.members.iter().find(|m| m.id == *id)
    }
}

impl Payload for Invite {
    const TYPE: &'static str = "invite";

    fn check(&self, _by: &Id) -> Result<()> {
        check_time(self.expires)?;
        if self.label.is_empty() {
            return Ok(());
        }
        text::check_visible(&self.label, MAX_LABEL)
    }
}

impl Payload for Join {
    const TYPE: &'static str = "join";

    fn check(&self, by: &Id) -> Result<()> {
        signed_by(&self.invite, by)?;
        text::check_display_name(&self.name)?;
        check_address(self.ip)?;
        check_form(&self.ip_sig)?;
        let signature = hex(&self.device_sig).ok_or(Refused::BadPayload)?;
        self.id.verify(
            &joining_text(&self.room, &self.invite, &self.id, self.ip),
            &signature,
        )
    }
}

impl Join {
    /// Signs for the device. The document itself is to be signed by the invite's key.
    pub fn new(room: Id, invite: Id, device: &Secret, name: &str, address: &Address) -> Self {
        let id = device.id();
        let signature = device.sign(&joining_text(&room, &invite, &id, address.ip));
        Join {
            room,
            invite,
            id,
            name: name.into(),
            ip: address.ip,
            ip_sig: address.ip_sig.clone(),
            device_sig: HEXLOWER.encode(&signature),
            machine: false,
        }
    }
}

/// Of a signature. `Rooms` checks it against the address key.
fn check_form(ip_sig: &str) -> Result<()> {
    hex::<64>(ip_sig).map(drop).ok_or(Refused::BadPayload)
}

fn joining_text(room: &Id, invite: &Id, device: &Id, ip: Ipv4Addr) -> Vec<u8> {
    let ids = [room, invite, device].map(|id| *id.as_bytes()).concat();
    [b"alan/v1/joining\0", &ids[..], &ip.octets()].concat()
}

/// Whether a device can have this address.
pub fn check_address(ip: Ipv4Addr) -> Result<()> {
    let edge = |n: u8| n == 0 || n == 255;
    match ip.octets() {
        [10, 213, c, d] if !edge(c) && !edge(d) => Ok(()),
        _ => Err(Refused::BadAddress),
    }
}

/// `http://` or `https://`, a host name or IPv4 address, and optionally a port and a final slash; nothing else, so
/// that every implementation reads it in the same way. As a regular expression, with a port of 1 to 65535:
/// `^https?://[a-z0-9]([a-z0-9.-]{0,251}[a-z0-9])?(:[1-9][0-9]{0,4})?/?$`
pub fn check_relay(url: &str) -> Result<()> {
    let good = || {
        let rest = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))?;
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        let (host, port) = rest.split_once(':').unwrap_or((rest, "443"));
        let edge = |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        let bytes = host.as_bytes();
        let host_good = bytes.len() <= 253
            && edge(bytes.first())
            && edge(bytes.last())
            && bytes.iter().all(|b| edge(Some(b)) || matches!(b, b'.' | b'-'));
        let port_good =
            !port.starts_with('0') && port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok();
        (host_good && port_good).then_some(())
    };
    good().ok_or(Refused::BadRelay)
}

fn signed_by(expected: &Id, by: &Id) -> Result<()> {
    (expected == by).then_some(()).ok_or(Refused::WrongSigner)
}

fn check_version(version: u64) -> Result<()> {
    (1..=MAX_NUMBER)
        .contains(&version)
        .then_some(())
        .ok_or(Refused::BadVersion)
}

fn check_time(time: u64) -> Result<()> {
    (time <= MAX_NUMBER).then_some(()).ok_or(Refused::BadTime)
}

fn at_most(count: usize, limit: usize) -> Result<()> {
    (count <= limit).then_some(()).ok_or(Refused::Limit)
}

fn unique<T: Ord + Hash>(items: impl IntoIterator<Item = T>) -> Result<BTreeSet<T>> {
    let mut seen = BTreeSet::new();
    for item in items {
        if !seen.insert(item) {
            return Err(Refused::Duplicate);
        }
    }
    Ok(seen)
}

/// Refuses a key that appears twice, which would otherwise be read differently by different programs.
fn unique_map<'de, D: Deserializer<'de>, V: Deserialize<'de>>(d: D) -> Result<BTreeMap<String, V>, D::Error> {
    struct Unique<V>(std::marker::PhantomData<V>);
    impl<'de, V: Deserialize<'de>> Visitor<'de> for Unique<V> {
        type Value = BTreeMap<String, V>;

        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("an object")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut result = BTreeMap::new();
            while let Some((key, value)) = map.next_entry()? {
                if result.insert(key, value).is_some() {
                    return Err(A::Error::custom("a key appears twice"));
                }
            }
            Ok(result)
        }
    }
    d.deserialize_map(Unique(std::marker::PhantomData))
}
