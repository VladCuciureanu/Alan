//! Codes that people copy, type, scan or get in a file. All name a front desk, whose address stands at the end, without
//! `https://`.
//!
//! Crockford's base32 in groups of 5 of: 1 byte kind, the content, and the first 2 bytes of
//! `SHA-256("alan/v1/code\0" + kind + content)`. Unused bits at the end are zero.

use sha2::{Digest, Sha256};

use crate::{
    Id, Refused, Result, Secret,
    desk::{Desk, check_address, is_on_this_pc},
    text::check_display_name,
};

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// The lower half of a kind is the version of its format, the upper half says what it is.
const INVITE: u8 = 0x03;
const PASS: u8 = 0x23;
const SETUP: u8 = 0x33;
const ROOM_BACKUP: u8 = 0x43;
const OWNER_BACKUP: u8 = 0x53;
/// Of the first Alan.
const OLDER: [u8; 2] = [0x01, 0x42];
/// Of a code, a link or a file.
const LONGEST: usize = 4096;

/// What an invite link holds. Whoever has it can join, so it is as secret as a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteCode {
    pub room: Id,
    pub key: Secret,
    pub desk: Desk,
}

/// What the link of a pass holds. Whoever has it can use it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassCode {
    pub key: Secret,
    /// What the owner calls the front desk. Nothing proves it.
    pub name: String,
    pub desk: Desk,
}

/// Every code there is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Code {
    Invite(InviteCode),
    Pass(PassCode),
    /// Makes its first user the owner of a new front desk.
    Setup {
        key: Secret,
        desk: Desk,
    },
    RoomBackup {
        key: Secret,
        desk: Desk,
    },
    OwnerBackup {
        key: Secret,
        desk: Desk,
    },
}

impl InviteCode {
    pub fn encode(&self) -> String {
        let keys = [*self.room.as_bytes(), self.key.to_bytes()].concat();
        encode(INVITE, &[keys, desk_bytes(&self.desk)].concat())
    }

    pub fn link(&self) -> String {
        link(&self.desk, &self.encode())
    }

    pub fn parse(text: &str) -> Result<Self> {
        match Code::parse(text)? {
            Code::Invite(code) => Ok(code),
            _ => Err(Refused::BadCode),
        }
    }
}

impl Code {
    pub fn encode(&self) -> String {
        match self {
            Code::Invite(code) => code.encode(),
            Code::Pass(PassCode { key, name, desk }) => {
                let name = [&[name.len() as u8], name.as_bytes()].concat();
                owned(PASS, desk, key, &name)
            }
            Code::Setup { key, desk } => owned(SETUP, desk, key, &[]),
            Code::OwnerBackup { key, desk } => owned(OWNER_BACKUP, desk, key, &[]),
            Code::RoomBackup { key, desk } => {
                encode(ROOM_BACKUP, &[&key.to_bytes()[..], &desk_bytes(desk)].concat())
            }
        }
    }

    pub fn link(&self) -> String {
        link(self.desk(), &self.encode())
    }

    pub fn desk(&self) -> &Desk {
        match self {
            Code::Invite(InviteCode { desk, .. }) | Code::Pass(PassCode { desk, .. }) => desk,
            Code::Setup { desk, .. } | Code::RoomBackup { desk, .. } | Code::OwnerBackup { desk, .. } => desk,
        }
    }

    /// Reads a code as somebody typed it, one link, or the content of a file, which is one link and at most one line
    /// end. A link has to lead to the front desk that the code names.
    pub fn parse(text: &str) -> Result<Self> {
        if text.len() > LONGEST {
            return Err(Refused::BadCode);
        }
        let Some((before, code)) = text.split_once('#') else {
            return Code::decode(text);
        };
        let code = code.strip_suffix('\n').unwrap_or(code);
        let code = code.strip_suffix('\r').unwrap_or(code).trim_end_matches(' ');
        if code.contains(char::is_whitespace) {
            return Err(Refused::BadCode);
        }
        let code = Code::decode(code)?;
        let before = before.trim_start_matches(' ');
        let leads_there = matches!(before, "" | "alan://join" | "alan://join/")
            || before.strip_suffix("/i") == Some(&code.desk().address);
        leads_there.then_some(code).ok_or(Refused::BadCode)
    }

    fn decode(typed: &str) -> Result<Self> {
        let content = decode(typed)?;
        let (kind, content) = content.split_first().ok_or(Refused::BadCode)?;
        let kind = *kind;
        let known = [INVITE, PASS, SETUP, ROOM_BACKUP, OWNER_BACKUP];
        if !known.contains(&kind) {
            return Err(match known.iter().any(|k| k & 0xf0 == kind & 0xf0 && kind > *k) {
                true => Refused::NewerFormat,
                false if OLDER.contains(&kind) => Refused::OlderFormat,
                false => Refused::BadCode,
            });
        }
        let (first, rest) = key_and_rest(content)?;
        if kind == ROOM_BACKUP {
            let (key, desk) = (Secret::from_bytes(&first), parse_desk(rest)?);
            return Ok(Code::RoomBackup { key, desk });
        }
        let (second, rest) = key_and_rest(rest)?;
        let (key, id) = (Secret::from_bytes(&second), Id::from_bytes(first));
        Ok(match kind {
            INVITE => Code::Invite(InviteCode {
                room: id,
                key,
                desk: parse_desk(rest)?,
            }),
            PASS => {
                let (length, rest) = rest.split_first().ok_or(Refused::BadCode)?;
                let (name, address) = rest
                    .split_at_checked(usize::from(*length))
                    .ok_or(Refused::BadCode)?;
                let name = std::str::from_utf8(name).map_err(|_| Refused::BadCode)?;
                check_display_name(name)?;
                Code::Pass(PassCode {
                    key,
                    name: name.into(),
                    desk: desk_at(id, address)?,
                })
            }
            SETUP => Code::Setup {
                key,
                desk: desk_at(id, rest)?,
            },
            _ => Code::OwnerBackup {
                key,
                desk: desk_at(id, rest)?,
            },
        })
    }
}

fn link(desk: &Desk, code: &str) -> String {
    format!("{}/i#{code}", desk.address)
}

/// Of what belongs to a front desk and to no room: its key comes first.
fn owned(kind: u8, desk: &Desk, key: &Secret, more: &[u8]) -> String {
    let keys = [*desk.id.as_bytes(), key.to_bytes()].concat();
    encode(kind, &[&keys[..], more, without_scheme(desk).as_bytes()].concat())
}

fn without_scheme(desk: &Desk) -> &str {
    desk.address.strip_prefix("https://").unwrap_or(&desk.address)
}

fn desk_bytes(desk: &Desk) -> Vec<u8> {
    [desk.id.as_bytes(), without_scheme(desk).as_bytes()].concat()
}

fn parse_desk(content: &[u8]) -> Result<Desk> {
    let (id, address) = key_and_rest(content)?;
    desk_at(Id::from_bytes(id), address)
}

/// One on this PC is read as well, but only tests use it: see `Desk`.
fn desk_at(id: Id, address: &[u8]) -> Result<Desk> {
    let address = std::str::from_utf8(address).map_err(|_| Refused::BadCode)?;
    if is_on_this_pc(address) {
        let address = address.into();
        return Ok(Desk { id, address });
    }
    let address = format!("https://{address}");
    check_address(&address)?;
    Ok(Desk { id, address })
}

fn key_and_rest(content: &[u8]) -> Result<([u8; 32], &[u8])> {
    let (key, rest) = content.split_first_chunk::<32>().ok_or(Refused::BadCode)?;
    Ok((*key, rest))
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

/// The kind and the content.
fn decode(typed: &str) -> Result<Vec<u8>> {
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
    Ok(rest.to_vec())
}
