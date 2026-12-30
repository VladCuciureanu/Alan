//! The content of every type of document. A room's documents are described in `DESIGN.md`, "Documents".

use std::{
    collections::{BTreeMap, BTreeSet},
    hash::Hash,
    net::Ipv4Addr,
};

use data_encoding::HEXLOWER;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    Id, Refused, Result, Secret,
    addresses::address,
    envelope::Payload,
    keys::hex,
    sealed::{Kind, check_lock, check_sealed},
};

/// Every document says it. It rises only for what an older Alan must not ignore.
pub const FORMAT: u64 = 3;
/// The largest integer that JavaScript represents exactly.
pub const MAX_NUMBER: u64 = (1 << 53) - 1;
pub const MAX_MEMBERS: usize = 250;
pub const MAX_ADMINS: usize = 50;
pub const MAX_REMOVED: usize = 500;
pub const MAX_CLOSED_INVITES: usize = 1000;
pub const MAX_SITES: usize = 100;
pub const MAX_RELAYS: usize = 4;
pub const MAX_LABEL: usize = 64;
/// Devices that one pass lets in.
pub const MAX_USES: u64 = 50;

/// What a later Alan has added and this one does not know. Whoever makes the next version carries it over.
pub type More = BTreeMap<String, Value>;

/// Signed by the owner key of a front desk, for that front desk only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registry {
    pub format: u64,
    pub version: u64,
    /// The devices that count as owner.
    pub owners: Vec<Id>,
    /// Who may create rooms, besides those that a pass allows it.
    pub creators: Vec<Id>,
    /// Who may not, although a pass allows it.
    pub no_creators: Vec<Id>,
    pub banned: Vec<Id>,
    /// Whether an invite to a room also lets a device in that is new to the front desk. Missing: yes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invites_let_in: Option<bool>,
    #[serde(flatten)]
    pub more: More,
}

/// Signed by the owner key. Lets devices in that the front desk does not know. Says nothing about whom it is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pass {
    pub format: u64,
    /// Its key. The secret half is in the link.
    pub pass: Id,
    pub uses: u64,
    pub expires: u64,
    /// Whether who comes with it may create rooms.
    pub create: bool,
    #[serde(flatten)]
    pub more: More,
}

/// Signed by the room key, like `Rules`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomDoc {
    pub format: u64,
    pub room: Id,
    pub version: u64,
    pub created_by: Id,
    #[serde(flatten)]
    pub more: More,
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
pub struct Rules {
    pub format: u64,
    pub room: Id,
    pub version: u64,
    pub admins: Vec<Id>,
    pub invite: Who,
    pub remove: Who,
    pub names_by: Who,
    /// Sealed: `About`.
    pub about: String,
    #[serde(flatten)]
    pub more: More,
}

/// What only members know of a room.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    pub name: String,
    #[serde(default)]
    pub relays: Vec<String>,
    #[serde(flatten)]
    pub more: More,
}

/// Signed by the room key or an admin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Members {
    pub format: u64,
    pub room: Id,
    pub version: u64,
    /// The version of the rules it was made under.
    pub rules: u64,
    pub expires: u64,
    /// Names the secret that seals what is new; see `RoomSecret::id`.
    pub secret: Id,
    /// The secret, locked for the room key.
    pub room_lock: String,
    /// Sealed: the former secrets that something is still sealed with, the newest first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub older: Option<String>,
    pub members: Vec<Member>,
    pub removed: Vec<Id>,
    pub closed_invites: Vec<Id>,
    /// Sealed: a list of `Site`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sites: Option<String>,
    #[serde(flatten)]
    pub more: More,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub id: Id,
    /// Sealed.
    pub name: String,
    /// Which of the device's addresses it has in this room.
    pub ip_n: u8,
    /// The secret, locked for this device.
    pub lock: String,
    /// The only members that this one talks to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<Vec<Id>>,
    /// A server or the like, not somebody's PC. Only for display.
    #[serde(default, skip_serializing_if = "is_false")]
    pub machine: bool,
    #[serde(flatten)]
    pub more: More,
}

impl Member {
    pub fn ip(&self) -> Ipv4Addr {
        address(&self.id, self.ip_n)
    }
}

fn is_false(value: &bool) -> bool {
    !value
}

/// A name in `.alan` for something that a member offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Site {
    pub id: Uuid,
    pub name: String,
    pub device: Id,
    /// Also has a name without the room in it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub short: bool,
    #[serde(flatten)]
    pub more: More,
}

/// Signed by the room key, or by whoever the rules allow to invite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invite {
    pub format: u64,
    pub room: Id,
    pub invite: Id,
    pub expires: u64,
    /// Names the secret in `lock`.
    pub secret: Id,
    /// The secret, locked for the invite's key.
    pub lock: String,
    /// Sealed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(flatten)]
    pub more: More,
}

/// Signed by the invite's key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Join {
    pub format: u64,
    pub room: Id,
    pub invite: Id,
    pub id: Id,
    /// Sealed.
    pub name: String,
    /// By the device, over `joining_text`, so that nobody can enter another device.
    pub device_sig: String,
    /// As in `Member`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub machine: bool,
    #[serde(flatten)]
    pub more: More,
}

impl Payload for Registry {
    const TYPE: &'static str = "registry";

    fn check(&self, _by: &Id) -> Result<()> {
        check_version(self.version)?;
        [&self.owners, &self.creators, &self.no_creators, &self.banned]
            .into_iter()
            .try_for_each(|ids| unique(ids).map(drop))
    }
}

impl Payload for Pass {
    const TYPE: &'static str = "pass";

    fn check(&self, _by: &Id) -> Result<()> {
        if !(1..=MAX_USES).contains(&self.uses) {
            return Err(Refused::Limit);
        }
        check_time(self.expires)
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
        at_most(self.admins.len(), MAX_ADMINS)?;
        unique(&self.admins)?;
        if self.remove == Who::Members || self.names_by == Who::Members {
            return Err(Refused::BadRight);
        }
        check_sealed(Kind::About, &self.about, self.version)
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
        check_lock(&self.room_lock)?;
        for m in &self.members {
            check_sealed(Kind::Name, &m.name, self.version)?;
            check_lock(&m.lock)?;
        }
        for (kind, text) in [(Kind::Older, &self.older), (Kind::Sites, &self.sites)] {
            text.iter()
                .try_for_each(|t| check_sealed(kind, t, self.version))?;
        }
        let ids = unique(self.members.iter().map(|m| &m.id))?;
        unique(self.members.iter().map(|m| m.ip()))?;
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
        check_lock(&self.lock)?;
        let mut label = self.label.iter();
        label.try_for_each(|label| check_sealed(Kind::Label, label, 0))
    }
}

impl Payload for Join {
    const TYPE: &'static str = "join";

    fn check(&self, by: &Id) -> Result<()> {
        signed_by(&self.invite, by)?;
        check_sealed(Kind::JoinName, &self.name, 0)?;
        let signature = hex(&self.device_sig).ok_or(Refused::BadPayload)?;
        self.id
            .verify(&joining_text(&self.room, &self.invite, &self.id), &signature)
    }
}

impl Join {
    /// Signs for the device. The document itself is to be signed by the invite's key.
    pub fn new(room: Id, invite: Id, device: &Secret, sealed_name: String) -> Self {
        let id = device.id();
        let signature = device.sign(&joining_text(&room, &invite, &id));
        Join {
            format: FORMAT,
            room,
            invite,
            id,
            name: sealed_name,
            device_sig: HEXLOWER.encode(&signature),
            machine: false,
            more: More::new(),
        }
    }
}

fn joining_text(room: &Id, invite: &Id, device: &Id) -> Vec<u8> {
    let ids = [room, invite, device].map(|id| *id.as_bytes()).concat();
    [b"alan/v1/joining\0", &ids[..]].concat()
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
