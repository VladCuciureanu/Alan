use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

pub type Result<T, E = Refused> = std::result::Result<T, E>;

macro_rules! refused {
    ($($name:ident $code:literal $text:literal,)*) => {
        /// Why something was refused. `code` is stable and used by `tests/vectors.json`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Refused { $(#[doc = $text] $name,)* }

        impl Refused {
            pub fn code(self) -> &'static str {
                match self { $(Refused::$name => $code,)* }
            }

            pub fn from_code(code: &str) -> Option<Self> {
                match code { $($code => Some(Refused::$name),)* _ => None }
            }
        }

        impl fmt::Display for Refused {
            fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str(match self { $(Refused::$name => $text,)* })
            }
        }
    };
}

refused! {
    TooLarge "too_large" "the document is too large",
    BadEnvelope "bad_envelope" "this is not a signed document",
    UnknownType "unknown_type" "the type of the document is unknown",
    BadSignature "bad_signature" "the document is altered or signed by another key",
    BadPayload "bad_payload" "the content has the wrong form",
    BadVersion "bad_version" "a version is 1 to 2^53-1",
    BadTime "bad_time" "a time is out of range",
    BadName "bad_name" "a name is 1 to 32 of a-z, 0-9 and -, without - at the ends",
    BadDisplayName "bad_display_name" "a display name has 1 to 32 visible characters",
    BadRelay "bad_relay" "this is not a relay address",
    BadRight "bad_right" "this right cannot be given to members",
    Duplicate "duplicate" "something is listed twice",
    NotAMember "not_a_member" "the content names somebody who is not a member",
    Contradiction "contradiction" "somebody is listed as a member and as removed",
    Limit "limit" "there are too many of these",
    WrongSigner "wrong_signer" "the document must be signed by another key",
    BadCode "bad_code" "the code is mistyped or incomplete",
    BadSealed "bad_sealed" "this is not a sealed text or a lock",
    BadDesk "bad_desk" "this is not the address of a front desk on the internet",
    NewerFormat "newer_format" "this was made by a newer Alan: please update Alan",
    OlderFormat "older_format" "this was made by an Alan that is too old",

    UnknownRoom "unknown_room" "this device is not in that room",
    MissingRules "missing_rules" "the room and its rules must be known first",
    WaitsForRules "waits_for_rules" "the list was made under newer rules, which must be known first",
    OlderRules "older_rules" "the list was made under older rules than the current list",
    MissingInvite "missing_invite" "the invite is not known",
    NotAllowed "not_allowed" "the signer may not do that",
    Protected "protected" "only the room key can change the room's creator or an admin",
    Older "older" "a newer version is known",
    Conflict "conflict" "another document of the same version is known",
    FutureVersion "future_version" "the version is higher than the time in seconds",
    TooFarAhead "too_far_ahead" "the expiry is too far ahead",
    Expired "expired" "it has expired",
    Closed "closed" "the invite is closed",
    AlreadyIn "already_in" "this device is in the room already",
    Used "used" "the invite was used already",
    Removed "removed" "this device was removed from the room",
    SameSecret "same_secret" "a list that removes somebody needs a new secret",
    NoSecret "no_secret" "this device cannot read the room yet",
    OtherDesk "other_desk" "the room is at another front desk",
    Full "full" "the room is full",
    NeverOpen "never_open" "this port is never opened",
    Damaged "damaged" "the stored state is damaged",
    NoKey "no_key" "the key cannot be used",
}

impl std::error::Error for Refused {}

/// As its code.
impl Serialize for Refused {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.code())
    }
}

impl<'de> Deserialize<'de> for Refused {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let code = String::deserialize(d)?;
        Refused::from_code(&code).ok_or_else(|| D::Error::custom("not a reason"))
    }
}
