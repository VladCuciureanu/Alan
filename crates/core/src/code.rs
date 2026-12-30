//! Codes that people copy and type: invites and backups of room keys. Both name the front desk of the room, whose
//! address stands at the end, without `https://`.
//!
//! Crockford's base32 in groups of 5 of: 1 byte kind, the content, and the first 2 bytes of
//! `SHA-256("alan/v1/code\0" + kind + content)`. Unused bits at the end are zero.

use sha2::{Digest, Sha256};

use crate::{
    Id, Refused, Result, Secret,
    desk::{Desk, check_address, is_on_this_pc},
};

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// The kind of an invite is the version of its format; that of a backup is the same with `BACKUP_BIT`.
const INVITE: u8 = 3;
const BACKUP_BIT: u8 = 0x40;
const BACKUP: u8 = BACKUP_BIT | INVITE;

/// What an invite link holds. Whoever has it can join, so it is as secret as a key.
#[derive(Debug, Clone)]
pub struct InviteCode {
    pub room: Id,
    pub key: Secret,
    pub desk: Desk,
}

impl InviteCode {
    pub fn encode(&self) -> String {
        let keys = [*self.room.as_bytes(), self.key.to_bytes()].concat();
        encode(INVITE, &[keys, desk_bytes(&self.desk)].concat())
    }

    pub fn link(&self) -> String {
        format!("{}/i#{}", self.desk.address, self.encode())
    }

    /// Reads a code, or a link that holds one behind `#`. The rest of the link means nothing.
    pub fn parse(typed: &str) -> Result<Self> {
        let content = decode(INVITE, after_hash(typed)?)?;
        let (room, rest) = key_and_rest(&content)?;
        let (key, desk) = key_and_rest(rest)?;
        Ok(InviteCode {
            room: Id::from_bytes(room),
            key: Secret::from_bytes(&key),
            desk: parse_desk(desk)?,
        })
    }
}

pub fn encode_backup(room_key: &Secret, desk: &Desk) -> String {
    encode(BACKUP, &[room_key.to_bytes().to_vec(), desk_bytes(desk)].concat())
}

pub fn parse_backup(typed: &str) -> Result<(Secret, Desk)> {
    let content = decode(BACKUP, typed)?;
    let (key, desk) = key_and_rest(&content)?;
    Ok((Secret::from_bytes(&key), parse_desk(desk)?))
}

fn desk_bytes(desk: &Desk) -> Vec<u8> {
    let address = desk.address.strip_prefix("https://").unwrap_or(&desk.address);
    [desk.id.as_bytes(), address.as_bytes()].concat()
}

/// One on this PC is read as well, but only tests use it: see `Desk`.
fn parse_desk(content: &[u8]) -> Result<Desk> {
    let (id, address) = key_and_rest(content)?;
    let address = std::str::from_utf8(address).map_err(|_| Refused::BadCode)?;
    let address = match is_on_this_pc(address) {
        true => address.into(),
        false => format!("https://{address}"),
    };
    if !is_on_this_pc(&address) {
        check_address(&address)?;
    }
    Ok(Desk {
        id: Id::from_bytes(id),
        address,
    })
}

fn key_and_rest(content: &[u8]) -> Result<([u8; 32], &[u8])> {
    let (key, rest) = content.split_first_chunk::<32>().ok_or(Refused::BadCode)?;
    Ok((*key, rest))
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
    if !rest_is_zero || checksum(rest) != *sum {
        return Err(Refused::BadCode);
    }
    // Later versions count up; the first Alan's invites had 1.
    let backup = kind & BACKUP_BIT;
    match rest.first() {
        Some(found) if *found == kind => {}
        Some(found) if found & 0xc0 == backup && *found > kind => return Err(Refused::NewerFormat),
        Some(found) if *found == [1, 0x42][usize::from(backup != 0)] => return Err(Refused::OlderFormat),
        _ => return Err(Refused::BadCode),
    }
    Ok(rest[1..].to_vec())
}
