//! Codes that people copy and type: invites and backups of room keys.
//!
//! Crockford's base32 in groups of 5 of: 1 byte kind, the content, and the first 2 bytes of
//! `SHA-256("alan/v1/code\0" + kind + content)`. Unused bits at the end are zero.

use sha2::{Digest, Sha256};

use crate::{Id, Refused, Result, Secret};

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// The kind of an invite is the version of its format.
const INVITE: u8 = 1;
const BACKUP: u8 = 0x42;

/// What an invite link holds. Whoever has it can join, so it is as secret as a key.
#[derive(Debug, Clone)]
pub struct InviteCode {
    pub room: Id,
    pub key: Secret,
}

impl InviteCode {
    pub fn encode(&self) -> String {
        encode(INVITE, &[*self.room.as_bytes(), self.key.to_bytes()].concat())
    }

    /// `host` is the control service's, without a scheme.
    pub fn link(&self, host: &str) -> String {
        format!("https://{host}/i#{}", self.encode())
    }

    /// Reads a code, or a link that holds one behind `#`. The rest of the link means nothing.
    pub fn parse(typed: &str) -> Result<Self> {
        let content = decode(INVITE, after_hash(typed)?)?;
        let (room, key) = content.split_at_checked(32).ok_or(Refused::BadCode)?;
        Ok(InviteCode {
            room: Id::from_bytes(room.try_into().map_err(|_| Refused::BadCode)?),
            key: Secret::from_bytes(key.try_into().map_err(|_| Refused::BadCode)?),
        })
    }
}

pub fn encode_backup(room_key: &Secret) -> String {
    encode(BACKUP, &room_key.to_bytes())
}

pub fn parse_backup(typed: &str) -> Result<Secret> {
    let content = decode(BACKUP, typed)?;
    let bytes = content.as_slice().try_into().map_err(|_| Refused::BadCode)?;
    Ok(Secret::from_bytes(bytes))
}

fn after_hash(typed: &str) -> Result<&str> {
    match typed.rsplit_once('#') {
        Some((_, code)) => Ok(code),
        None => Ok(typed),
    }
}

fn checksum(data: &[u8]) -> [u8; 2] {
    let hash = Sha256::new()
        .chain_update(b"alan/v1/code\0")
        .chain_update(data)
        .finalize();
    [hash[0], hash[1]]
}

fn encode(kind: u8, content: &[u8]) -> String {
    let mut data = [&[kind], content].concat();
    data.extend(checksum(&data));

    let mut code = String::new();
    let (mut bits, mut count, mut digits) = (0u32, 0, 0);
    let mut push = |value: u32| {
        if digits > 0 && digits % 5 == 0 {
            code.push('-');
        }
        digits += 1;
        code.push(char::from(ALPHABET[(value & 31) as usize]));
    };
    for byte in data {
        bits = bits << 8 | u32::from(byte);
        count += 8;
        while count >= 5 {
            count -= 5;
            push(bits >> count);
        }
    }
    if count > 0 {
        push(bits << (5 - count));
    }
    code
}

fn decode(kind: u8, typed: &str) -> Result<Vec<u8>> {
    if typed.len() > 1000 {
        return Err(Refused::BadCode);
    }
    let mut data = Vec::new();
    let (mut bits, mut count) = (0u32, 0);
    for c in typed.chars().filter(|c| !c.is_whitespace() && *c != '-') {
        let c = match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        };
        let value = ALPHABET.iter().position(|a| char::from(*a) == c);
        bits = bits << 5 | value.ok_or(Refused::BadCode)? as u32;
        count += 5;
        if count >= 8 {
            count -= 8;
            data.push((bits >> count) as u8);
        }
    }
    let rest_is_zero = count < 5 && bits & ((1 << count) - 1) == 0;
    let (rest, sum) = data.split_last_chunk::<2>().ok_or(Refused::BadCode)?;
    if !rest_is_zero || checksum(rest) != *sum || rest.first() != Some(&kind) {
        return Err(Refused::BadCode);
    }
    Ok(rest[1..].to_vec())
}
