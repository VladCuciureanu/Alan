use std::{fmt, str::FromStr};

use data_encoding::HEXLOWER;
use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

use crate::{Refused, Result, envelope::signed_bytes};

/// A public key: of a device, a room, an invite, a pass, a front desk or its owner. For iroh: `EndpointId::from_bytes(id.as_bytes())`.
///
/// Holding one does not mean that the bytes are a usable key; `verify` and iroh find that out.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id([u8; 32]);

impl Id {
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Id(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Refuses keys of small order and keys or signatures that are not in their canonical form.
    pub(crate) fn verify(&self, message: &[u8], signature: &[u8; 64]) -> Result<()> {
        let key = VerifyingKey::from_bytes(&self.0).map_err(|_| Refused::BadSignature)?;
        if key.to_edwards().compress().to_bytes() != self.0 {
            return Err(Refused::BadSignature);
        }
        key.verify_strict(message, &Signature::from_bytes(signature))
            .map_err(|_| Refused::BadSignature)
    }

    /// The same key for X25519, as libsodium converts it.
    pub(crate) fn to_x25519(self) -> Option<[u8; 32]> {
        let key = VerifyingKey::from_bytes(&self.0).ok()?;
        Some(key.to_montgomery().to_bytes())
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&HEXLOWER.encode(&self.0))
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&HEXLOWER.encode(&self.0[..5]))
    }
}

impl FromStr for Id {
    type Err = Refused;

    fn from_str(text: &str) -> Result<Self> {
        hex(text).map(Id).ok_or(Refused::BadPayload)
    }
}

impl Serialize for Id {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Id {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        text.parse().map_err(|_| D::Error::custom("not a key"))
    }
}

/// Exactly `N` bytes as lower-case hex digits.
pub(crate) fn hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    HEXLOWER.decode(text.as_bytes()).ok()?.try_into().ok()
}

/// Signs documents with a key that may be out of reach, for example in another process.
pub trait Signer: Send + Sync {
    /// The public key.
    fn id(&self) -> Id;

    /// The signature of a document of this type. May refuse what the key is not for.
    fn sign_document(&self, kind: &str, payload: &[u8]) -> Result<[u8; 64]>;
}

impl Signer for Secret {
    fn id(&self) -> Id {
        self.id()
    }

    fn sign_document(&self, kind: &str, payload: &[u8]) -> Result<[u8; 64]> {
        Ok(self.sign(&signed_bytes(kind, payload)))
    }
}

/// A secret key: of a device, a room, an invite, a pass, a front desk or its owner. The caller supplies the random bytes.
#[derive(Clone)]
pub struct Secret(SigningKey);

impl Secret {
    pub fn from_bytes(bytes: &[u8; 32]) -> Self {
        Secret(SigningKey::from_bytes(bytes))
    }

    pub fn to_bytes(&self) -> [u8; 32] {
        self.0.to_bytes()
    }

    pub fn id(&self) -> Id {
        Id(self.0.verifying_key().to_bytes())
    }

    pub(crate) fn to_x25519(&self) -> [u8; 32] {
        self.0.to_scalar_bytes()
    }

    pub(crate) fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.0.sign(message).to_bytes()
    }
}

impl PartialEq for Secret {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl Eq for Secret {}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Secret(of {:?})", self.id())
    }
}
