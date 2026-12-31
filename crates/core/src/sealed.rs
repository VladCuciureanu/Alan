//! What only the members of a room can read. `docs/design.md`, "What the front desk cannot read", describes the bytes.
//!
//! HPKE and AES-GCM do the work; this only says what goes in.

use std::fmt;

use aes_gcm::{Aes256Gcm, KeyInit, aead::Aead, aead::Payload};
use data_encoding::BASE64;
use hpke::{
    Deserializable, OpModeR, OpModeS, Serializable, aead::AesGcm256, kdf::HkdfSha256,
    kem::X25519HkdfSha256 as X25519,
};
use rand_core::{Infallible, TryCryptoRng, TryRng};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use crate::{Id, Refused, Result, Secret, documents::MAX_NUMBER};

/// Fills a piece of memory with random bytes. This crate has no source of its own.
pub type Random<'a> = &'a mut dyn FnMut(&mut [u8]);

const LOCK: usize = 32 + 32 + TAG;
const TAG: usize = 16;
const NONCE: usize = 12;
/// The marks of the secret and the version, and the nonce.
const HEAD: usize = 8 + 8 + NONCE;
/// Contents are filled up to a multiple of this.
const STEP: usize = 32;

/// Which field a sealed text belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    About,
    Name,
    Sites,
    Older,
    Label,
    JoinName,
    Relay,
}

impl Kind {
    fn text(self) -> &'static str {
        match self {
            Kind::About => "rules/about",
            Kind::Name => "members/name",
            Kind::Sites => "members/sites",
            Kind::Older => "members/older",
            Kind::Label => "invite/label",
            Kind::JoinName => "join/name",
            Kind::Relay => "relay",
        }
    }

    /// The longest content, in bytes.
    pub const fn longest(self) -> usize {
        match self {
            Kind::About => 2048,
            Kind::Name | Kind::JoinName => 160,
            Kind::Label | Kind::Relay => 288,
            Kind::Sites | Kind::Older => 32 * 1024,
        }
    }
}

/// Reads the texts of one room.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Stored", into = "Stored")]
pub struct RoomSecret {
    room: Id,
    bytes: [u8; 32],
    id: Id,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    room: Id,
    /// As an `Id` only for its hexadecimal form.
    secret: Id,
}

impl From<Stored> for RoomSecret {
    fn from(s: Stored) -> Self {
        RoomSecret::new(s.room, *s.secret.as_bytes())
    }
}

impl From<RoomSecret> for Stored {
    fn from(s: RoomSecret) -> Self {
        Stored {
            room: s.room,
            secret: Id::from_bytes(s.bytes),
        }
    }
}

impl fmt::Debug for RoomSecret {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "RoomSecret({:?})", self.id)
    }
}

impl RoomSecret {
    pub fn new(room: Id, bytes: [u8; 32]) -> Self {
        let text = [b"alan/v3/secret\0", &room.as_bytes()[..], &bytes].concat();
        RoomSecret {
            room,
            bytes,
            id: Id::from_bytes(Sha256::digest(text).into()),
        }
    }

    pub(crate) fn random(room: Id, random: Random) -> Self {
        let mut bytes = [0; 32];
        random(&mut bytes);
        RoomSecret::new(room, bytes)
    }

    /// What documents call it, as an `Id` only for its hexadecimal form.
    pub fn id(&self) -> Id {
        self.id
    }

    pub(crate) fn room(&self) -> Id {
        self.room
    }

    pub(crate) fn to_bytes(&self) -> [u8; 32] {
        self.bytes
    }

    fn info(room: &Id, secret: &Id) -> Vec<u8> {
        [b"alan/v3/lock\0", &room.as_bytes()[..], secret.as_bytes()].concat()
    }

    /// Only `to` can take the secret out again. For an id that is no usable key, nobody can: such an entry must not
    /// stand in the way of a change.
    pub fn lock(&self, to: &Id, random: Random) -> String {
        let mut locked = || {
            let key = <X25519 as hpke::Kem>::PublicKey::from_bytes(&to.to_x25519()?).ok()?;
            let info = RoomSecret::info(&self.room, &self.id);
            let (key, text) = hpke::single_shot_seal_with_rng::<AesGcm256, HkdfSha256, X25519>(
                &OpModeS::Base,
                &key,
                &info,
                &self.bytes,
                to.as_bytes(),
                &mut Dice(random),
            )
            .ok()?;
            Some([&key.to_bytes()[..], &text].concat())
        };
        BASE64.encode(&locked().unwrap_or(vec![0; LOCK]))
    }

    /// Seals a content about `about`, for example a member.
    pub fn seal<T: Serialize>(
        &self,
        kind: Kind,
        about: Option<&Id>,
        version: u64,
        content: &T,
        random: Random,
    ) -> Result<String> {
        let mut text = serde_json::to_vec(content).map_err(|_| Refused::BadPayload)?;
        text.resize(text.len().next_multiple_of(STEP), b' ');
        if text.len() > kind.longest() {
            return Err(Refused::Limit);
        }
        let mut nonce = [0; NONCE];
        random(&mut nonce);
        let payload = Payload {
            msg: &text,
            aad: &self.bound_to(kind, about, version),
        };
        let sealed = self.cipher().encrypt(&nonce.into(), payload);
        let sealed = sealed.map_err(|_| Refused::BadSealed)?;
        let version = version.to_be_bytes();
        Ok(BASE64.encode(&[mark(&self.id), &version[..], &nonce, &sealed].concat()))
    }

    /// `None` if it was sealed with another secret, for another place, or altered.
    pub fn open<T: DeserializeOwned>(&self, kind: Kind, about: Option<&Id>, text: &str) -> Option<T> {
        let parts = Parts::read(text)?;
        if !parts.is_of(&self.id) {
            return None;
        }
        let payload = Payload {
            msg: &parts.sealed,
            aad: &self.bound_to(kind, about, parts.version),
        };
        let content = self.cipher().decrypt(&parts.nonce.into(), payload).ok()?;
        serde_json::from_slice(&content).ok()
    }

    fn cipher(&self) -> Aes256Gcm {
        Aes256Gcm::new(&self.bytes.into())
    }

    fn bound_to(&self, kind: Kind, about: Option<&Id>, version: u64) -> Vec<u8> {
        let nobody = Id::from_bytes([0; 32]);
        let mut text = format!("alan/v3/sealed\0{}\0", kind.text()).into_bytes();
        for id in [&self.room, about.unwrap_or(&nobody), &self.id] {
            text.extend(id.as_bytes());
        }
        text.extend(version.to_be_bytes());
        text
    }
}

impl Secret {
    /// Takes out what `RoomSecret::lock` made for this key. `None` if it is not the secret that `secret` names.
    pub fn unlock(&self, room: &Id, secret: &Id, lock: &str) -> Option<RoomSecret> {
        let bytes = BASE64.decode(lock.as_bytes()).ok()?;
        let (key, text) = bytes.split_at_checked(32)?;
        let bytes = hpke::single_shot_open::<AesGcm256, HkdfSha256, X25519>(
            &OpModeR::Base,
            &<X25519 as hpke::Kem>::PrivateKey::from_bytes(&self.to_x25519()).ok()?,
            &<X25519 as hpke::Kem>::EncappedKey::from_bytes(key).ok()?,
            &RoomSecret::info(room, secret),
            text,
            self.id().as_bytes(),
        );
        let found = RoomSecret::new(*room, bytes.ok()?.try_into().ok()?);
        (found.id == *secret).then_some(found)
    }
}

fn mark(secret: &Id) -> &[u8] {
    &secret.as_bytes()[..8]
}

/// What everybody can see of a sealed text.
pub(crate) struct Parts {
    mark: Vec<u8>,
    pub(crate) version: u64,
    nonce: [u8; NONCE],
    sealed: Vec<u8>,
}

impl Parts {
    pub(crate) fn read(text: &str) -> Option<Self> {
        let bytes = BASE64.decode(text.as_bytes()).ok()?;
        let (head, sealed) = bytes.split_at_checked(HEAD)?;
        Some(Parts {
            mark: head[..8].into(),
            version: u64::from_be_bytes(head[8..16].try_into().ok()?),
            nonce: head[16..].try_into().ok()?,
            sealed: sealed.into(),
        })
    }

    pub(crate) fn is_of(&self, secret: &Id) -> bool {
        self.mark == mark(secret)
    }
}

/// Everything that can be said without the secret. `newest` is the highest version that it may have been made for.
pub fn check_sealed(kind: Kind, text: &str, newest: u64) -> Result<()> {
    let good = || {
        // Before decoding, so that a huge text costs nothing.
        if text.len() > (HEAD + kind.longest() + TAG).div_ceil(3) * 4 {
            return None;
        }
        let parts = Parts::read(text)?;
        let length = parts.sealed.len().checked_sub(TAG)?;
        let versions = match newest {
            0 => 0..=0,
            newest => 1..=newest.min(MAX_NUMBER),
        };
        let fits = length > 0 && length.is_multiple_of(STEP) && length <= kind.longest();
        (fits && versions.contains(&parts.version)).then_some(())
    };
    good().ok_or(Refused::BadSealed)
}

pub fn check_lock(lock: &str) -> Result<()> {
    let bytes = BASE64.decode(lock.as_bytes()).map_err(|_| Refused::BadSealed)?;
    (bytes.len() == LOCK).then_some(()).ok_or(Refused::BadSealed)
}

struct Dice<'a>(Random<'a>);

impl TryRng for Dice<'_> {
    type Error = Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Infallible> {
        let mut bytes = [0; 4];
        (self.0)(&mut bytes);
        Ok(u32::from_le_bytes(bytes))
    }

    fn try_next_u64(&mut self) -> Result<u64, Infallible> {
        let mut bytes = [0; 8];
        (self.0)(&mut bytes);
        Ok(u64::from_le_bytes(bytes))
    }

    fn try_fill_bytes(&mut self, to: &mut [u8]) -> Result<(), Infallible> {
        (self.0)(to);
        Ok(())
    }
}

impl TryCryptoRng for Dice<'_> {}
