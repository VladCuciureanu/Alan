//! Signed documents: `{"type", "payload", "by", "sig"}`.

use std::fmt;

use data_encoding::{BASE64, HEXLOWER};
use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{DeserializeOwned, Error, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Value};

use crate::{
    Id, Refused, Result, Secret, Signer,
    documents::{FORMAT, Invite, Join, MAX_NUMBER, Members, Pass, Registry, RoomDoc, Rules},
    keys::hex,
};

/// Of the envelope as JSON without spaces.
pub const MAX_ENVELOPE: usize = 256 * 1024;

/// A document as it travels. Nothing in it is checked before `open`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    #[serde(rename = "type")]
    pub kind: String,
    pub payload: String,
    pub by: String,
    pub sig: String,
}

/// The content of one type of document.
pub trait Payload: Serialize + DeserializeOwned + Sized {
    const TYPE: &'static str;

    /// Everything that can be said about the content alone and its signer.
    fn check(&self, by: &Id) -> Result<()>;
}

/// A document whose signature and content were checked. Whether it applies is for `Rooms` to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed<T> {
    envelope: Envelope,
    by: Id,
    content: T,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Document {
    Registry(Signed<Registry>),
    Pass(Signed<Pass>),
    Room(Signed<RoomDoc>),
    Rules(Signed<Rules>),
    Members(Signed<Members>),
    Invite(Signed<Invite>),
    Join(Signed<Join>),
}

impl Envelope {
    pub fn parse(json: &[u8]) -> Result<Self> {
        if json.len() > MAX_ENVELOPE {
            return Err(Refused::TooLarge);
        }
        let envelope = serde_json::from_slice::<Strict>(json).map_err(|_| Refused::BadEnvelope)?;
        exact(envelope.0).ok_or(Refused::BadEnvelope)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("strings only")
    }

    /// Checks signature and content.
    pub fn open(&self) -> Result<Document> {
        Ok(match self.kind.as_str() {
            Registry::TYPE => Document::Registry(self.open_as()?),
            Pass::TYPE => Document::Pass(self.open_as()?),
            RoomDoc::TYPE => Document::Room(self.open_as()?),
            Rules::TYPE => Document::Rules(self.open_as()?),
            Members::TYPE => Document::Members(self.open_as()?),
            Invite::TYPE => Document::Invite(self.open_as()?),
            Join::TYPE => Document::Join(self.open_as()?),
            _ => return Err(Refused::UnknownType),
        })
    }

    pub fn open_as<T: Payload>(&self) -> Result<Signed<T>> {
        if self.kind != T::TYPE {
            return Err(Refused::UnknownType);
        }
        // The smallest JSON of these strings; whether it needed escapes shows in the checks below.
        let frame = r#"{"type":"","payload":"","by":"","sig":""}"#.len();
        if frame + self.kind.len() + self.payload.len() + self.by.len() + self.sig.len() > MAX_ENVELOPE {
            return Err(Refused::TooLarge);
        }
        let by = Id::from_bytes(hex(&self.by).ok_or(Refused::BadEnvelope)?);
        let signature = hex(&self.sig).ok_or(Refused::BadEnvelope)?;
        let payload = BASE64
            .decode(self.payload.as_bytes())
            .map_err(|_| Refused::BadEnvelope)?;
        by.verify(&signed_bytes(T::TYPE, &payload), &signature)?;
        let content: T = read(&payload)?;
        content.check(&by)?;
        Ok(Signed {
            envelope: self.clone(),
            by,
            content,
        })
    }
}

impl<T: Payload> Signed<T> {
    /// Signs after the same checks that every reader makes.
    pub fn new(content: T, key: &dyn Signer) -> Result<Self> {
        let by = key.id();
        content.check(&by)?;
        let payload = serde_json::to_vec(&content).map_err(|_| Refused::BadPayload)?;
        let envelope = envelope(T::TYPE, &payload, &by, &key.sign_document(T::TYPE, &payload)?);
        if envelope.to_json().len() > MAX_ENVELOPE {
            return Err(Refused::TooLarge);
        }
        Ok(Signed {
            envelope,
            by,
            content,
        })
    }
}

impl<T> Signed<T> {
    pub fn envelope(&self) -> &Envelope {
        &self.envelope
    }

    pub fn into_envelope(self) -> Envelope {
        self.envelope
    }

    pub fn by(&self) -> &Id {
        &self.by
    }

    pub fn content(&self) -> &T {
        &self.content
    }
}

impl<T> Serialize for Signed<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.envelope.serialize(s)
    }
}

/// Checks the signature again: a stored document is trusted no more than a received one.
impl<'de, T: Payload> Deserialize<'de> for Signed<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Envelope::deserialize(d)?.open_as().map_err(D::Error::custom)
    }
}

/// Signs any bytes as a payload, unchecked.
pub fn seal(kind: &str, payload: &[u8], key: &Secret) -> Envelope {
    envelope(kind, payload, &key.id(), &key.sign(&signed_bytes(kind, payload)))
}

fn envelope(kind: &str, payload: &[u8], by: &Id, signature: &[u8; 64]) -> Envelope {
    Envelope {
        kind: kind.into(),
        payload: BASE64.encode(payload),
        by: by.to_string(),
        sig: HEXLOWER.encode(signature),
    }
}

/// Whether the key of `room` may sign this: a correct document of that room and of a type that room keys sign.
pub fn check_for_room(room: &Id, kind: &str, payload: &[u8]) -> Result<()> {
    if payload.len() > MAX_ENVELOPE {
        return Err(Refused::TooLarge);
    }
    fn room_in<T: Payload>(payload: &[u8], by: &Id, room: impl Fn(&T) -> Id) -> Result<Id> {
        let content: T = read(payload)?;
        content.check(by)?;
        Ok(room(&content))
    }
    let of = match kind {
        RoomDoc::TYPE => room_in(payload, room, |d: &RoomDoc| d.room)?,
        Rules::TYPE => room_in(payload, room, |d: &Rules| d.room)?,
        Members::TYPE => room_in(payload, room, |d: &Members| d.room)?,
        Invite::TYPE => room_in(payload, room, |d: &Invite| d.room)?,
        Registry::TYPE | Pass::TYPE | Join::TYPE => return Err(Refused::WrongSigner),
        _ => return Err(Refused::UnknownType),
    };
    (of == *room).then_some(()).ok_or(Refused::WrongSigner)
}

/// Reads a payload. The format comes first, because one of a newer format may look different.
fn read<T: Payload>(payload: &[u8]) -> Result<T> {
    let Strict(form) = serde_json::from_slice(payload).map_err(|_| Refused::BadPayload)?;
    match form.get("format").and_then(Value::as_u64) {
        Some(FORMAT) => exact(form).ok_or(Refused::BadPayload),
        Some(newer) if newer > FORMAT => Err(Refused::NewerFormat),
        Some(_) => Err(Refused::OlderFormat),
        None => Err(Refused::BadPayload),
    }
}

/// serde also reads `[1, 2]` or `null` where an object or nothing is meant. One meaning has one form here. Unknown
/// fields are part of the content, see `documents::More`.
fn exact<T: Serialize + DeserializeOwned>(form: Value) -> Option<T> {
    let content = T::deserialize(&form).ok()?;
    (serde_json::to_value(&content).ok()? == form).then_some(content)
}

/// JSON that every program reads in the same way: no key twice in one object, and no numbers but whole ones from 0
/// to 2^53-1.
struct Strict(Value);

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(StrictVisitor).map(Strict)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("plain JSON")
    }

    fn visit_unit<E: Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E: Error>(self, value: bool) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_u64<E: Error>(self, value: u64) -> Result<Value, E> {
        match value <= MAX_NUMBER {
            true => Ok(value.into()),
            false => Err(E::custom("a number is too large")),
        }
    }

    fn visit_str<E: Error>(self, value: &str) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut all = Vec::new();
        while let Some(Strict(value)) = seq.next_element()? {
            all.push(value);
        }
        Ok(all.into())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut all = Map::new();
        while let Some((key, Strict(value))) = map.next_entry::<String, Strict>()? {
            if all.insert(key, value).is_some() {
                return Err(A::Error::custom("a key appears twice"));
            }
        }
        Ok(all.into())
    }
}

pub(crate) fn signed_bytes(kind: &str, payload: &[u8]) -> Vec<u8> {
    [b"alan/v1/", kind.as_bytes(), b"\0", payload].concat()
}
