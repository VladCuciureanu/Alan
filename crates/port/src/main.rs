//! Keeps a UDP port open at a provider that shares one public address between customers, and writes down under which
//! address others reach it. Docker Desktop uses another port for every destination, so a gateway cannot do this itself.
//!
//! No game traffic comes through here. The router forwards <port> to the gateway's own port; this program only holds the
//! way to the outside open, by asking public STUN servers from <port> under which address they see it.
//!
//! This works where the provider lets everybody answer to an open port (a "full cone"). Otherwise the address in the
//! file is of no use, and the gateway is reached through a relay, as without this program.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::{
    env, fs,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};

/// Of two providers. Both have to see the same address, or others would not reach it either.
const SERVERS: [&str; 2] = ["stun.cloudflare.com:3478", "stun.l.google.com:19302"];
/// the provider forgets a port after 10 to 15 seconds of silence (measured 2026-12-29), others after 30 or more.
const EVERY: Duration = Duration::from_secs(5);
const ANSWER: Duration = Duration::from_secs(1);
const TRIES: usize = 3;
/// So many rounds without an answer, and the address is no longer promised.
const PATIENCE: u32 = 3;
const MAGIC: u32 = 0x2112_a442;
const HEADER: usize = 20;

fn main() -> Result<()> {
    let ports: Vec<(u16, PathBuf)> = env::args()
        .skip(1)
        .map(|arg| parse(&arg))
        .collect::<Result<_>>()?;
    ensure!(!ports.is_empty(), "usage: alan-port <port>=<file> ...");
    #[cfg(windows)]
    low_trust().context("cannot give up rights")?;
    let threads: Vec<_> = ports
        .into_iter()
        .map(|(port, file)| thread::spawn(move || keep(port, &file)))
        .collect();
    for thread in threads {
        let _ = thread.join();
    }
    Ok(())
}

/// Windows' low trust level for this whole process, for good: from here on it can only write where a folder allows
/// that level. The label on the program's file would do the same, but then Windows asks at every start.
#[cfg(windows)]
fn low_trust() -> std::io::Result<()> {
    use std::{io::Error, mem::size_of, ptr::null_mut};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        Security::{
            CreateWellKnownSid, SECURITY_MAX_SID_SIZE, SID_AND_ATTRIBUTES, SetTokenInformation,
            TOKEN_ADJUST_DEFAULT, TOKEN_MANDATORY_LABEL, TokenIntegrityLevel, WinLowLabelSid,
        },
        System::{
            SystemServices::SE_GROUP_INTEGRITY,
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    };
    let mut sid = [0u32; SECURITY_MAX_SID_SIZE as usize / 4];
    let mut size = SECURITY_MAX_SID_SIZE;
    let mut token: HANDLE = null_mut();
    // SAFETY: the buffers live until the end of this function and are as large as said; the token is closed once.
    unsafe {
        if CreateWellKnownSid(WinLowLabelSid, null_mut(), sid.as_mut_ptr().cast(), &mut size) == 0
            || OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_DEFAULT, &mut token) == 0
        {
            return Err(Error::last_os_error());
        }
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: sid.as_mut_ptr().cast(),
                Attributes: SE_GROUP_INTEGRITY as u32,
            },
        };
        let length = size_of::<TOKEN_MANDATORY_LABEL>() as u32 + size;
        let done = SetTokenInformation(token, TokenIntegrityLevel, (&raw const label).cast(), length);
        let error = Error::last_os_error();
        CloseHandle(token);
        if done == 0 { Err(error) } else { Ok(()) }
    }
}

fn parse(arg: &str) -> Result<(u16, PathBuf)> {
    let (port, file) = arg.split_once('=').context("expected <port>=<file>")?;
    let port = port.parse().context("wrong port")?;
    ensure!(port != 0 && !file.is_empty(), "expected <port>=<file>");
    Ok((port, file.into()))
}

fn keep(port: u16, file: &Path) {
    let mut last = None;
    loop {
        // Also after errors with a new socket: the PC may have slept or changed its network.
        if let Err(e) = hold(port, file, &mut last) {
            eprintln!("port {port}: {e:#}");
        }
        thread::sleep(EVERY);
    }
}

fn hold(port: u16, file: &Path, last: &mut Option<SocketAddrV4>) -> Result<()> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).context("cannot use the port")?;
    // One from an earlier run may be wrong by now. Only whoever holds the port may say so: a second copy of this program
    // must not take away what the first one wrote.
    if last.is_none() {
        write(file, None);
    }
    let mut silent = 0;
    for turn in 0.. {
        // They take turns. Only where something changed does the other one have to confirm it.
        let mut seen: Vec<_> = ask(&socket, SERVERS[turn % 2]).into_iter().collect();
        if last.is_none() || seen.first() != last.as_ref() {
            seen.extend(ask(&socket, SERVERS[(turn + 1) % 2]));
        }
        silent = if seen.is_empty() { silent + 1 } else { 0 };
        let address = if seen.is_empty() && silent < PATIENCE {
            *last
        } else {
            agreed(&seen)
        };
        // Also if somebody removed the file.
        if address != *last || address.is_some() != file.exists() {
            eprintln!(
                "port {port}: {}",
                address.map_or("not reachable".into(), |a| a.to_string())
            );
            write(file, address);
            *last = address;
        }
        ensure!(silent < PATIENCE, "no answer");
        thread::sleep(EVERY);
    }
    Ok(())
}

/// The address that all of them saw, if others can use it.
fn agreed(seen: &[SocketAddrV4]) -> Option<SocketAddrV4> {
    let first = *seen.first()?;
    (seen.iter().all(|a| *a == first) && is_public(*first.ip()) && first.port() != 0).then_some(first)
}

fn is_public(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || a == 0
        || a >= 224
        || (a == 100 && b & 0xc0 == 64))
}

/// Whole or not at all: the gateway reads at any time.
fn write(file: &Path, address: Option<SocketAddrV4>) {
    let result = match address {
        Some(address) => {
            let new = file.with_extension("new");
            fs::write(&new, format!("{address}\n")).and_then(|()| fs::rename(&new, file))
        }
        None => match fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    };
    if let Err(e) = result {
        eprintln!("{}: {e}", file.display());
    }
}

fn ask(socket: &UdpSocket, server: &str) -> Option<SocketAddrV4> {
    let server = server.to_socket_addrs().ok()?.find(SocketAddr::is_ipv4)?;
    for _ in 0..TRIES {
        let mut id = [0; 12];
        getrandom::fill(&mut id).ok()?;
        socket.send_to(&question(&id), server).ok()?;
        let until = Instant::now() + ANSWER;
        while let Some(left) = until
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
        {
            socket.set_read_timeout(Some(left)).ok()?;
            let mut buffer = [0; 1500];
            // Windows reports here that an earlier packet was refused. That is no reason to stop listening.
            let Ok((length, from)) = socket.recv_from(&mut buffer) else {
                continue;
            };
            if from == server
                && let Some(address) = answer(&buffer[..length], &id)
            {
                return Some(address);
            }
        }
    }
    None
}

fn question(id: &[u8; 12]) -> [u8; HEADER] {
    let mut packet = [0; HEADER];
    packet[1] = 1;
    packet[4..8].copy_from_slice(&MAGIC.to_be_bytes());
    packet[8..].copy_from_slice(id);
    packet
}

/// The IPv4 address in XOR-MAPPED-ADDRESS (RFC 8489), if this answers the question with this id.
fn answer(packet: &[u8], id: &[u8; 12]) -> Option<SocketAddrV4> {
    let (header, mut rest) = packet.split_at_checked(HEADER)?;
    if header[..2] != [1, 1] || header[4..8] != MAGIC.to_be_bytes() || header[8..] != *id {
        return None;
    }
    loop {
        let (head, after) = rest.split_at_checked(4)?;
        let kind = u16::from_be_bytes([head[0], head[1]]);
        let length = usize::from(u16::from_be_bytes([head[2], head[3]]));
        let value = after.get(..length)?;
        if kind == 0x0020
            && let [_, 1, p0, p1, a, b, c, d] = *value
        {
            let port = u16::from_be_bytes([p0, p1]) ^ (MAGIC >> 16) as u16;
            let ip = u32::from_be_bytes([a, b, c, d]) ^ MAGIC;
            return Some(SocketAddrV4::new(ip.into(), port));
        }
        rest = after.get(length.next_multiple_of(4)..)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: [u8; 12] = *b"abcdefghijkl";

    fn packet(attributes: &[u8]) -> Vec<u8> {
        let mut packet = question(&ID).to_vec();
        packet[0] = 1;
        packet.extend_from_slice(attributes);
        packet
    }

    #[test]
    fn reads_the_address() {
        // RFC 5769, 2.2: 192.0.2.1:32853, here behind a SOFTWARE attribute with padding
        let mut attributes = b"\x80\x22\x00\x0btest vector ".to_vec();
        attributes.extend([0, 0x20, 0, 8, 0, 1, 0xa1, 0x47, 0xe1, 0x12, 0xa6, 0x43]);
        let expected = Some("192.0.2.1:32853".parse().unwrap());
        assert_eq!(answer(&packet(&attributes), &ID), expected);
        assert_eq!(answer(&packet(&attributes), b"another one."), None);
        let mut request = packet(&attributes);
        request[0] = 0;
        assert_eq!(answer(&request, &ID), None);
    }

    #[test]
    fn survives_broken_packets() {
        let whole = packet(&[0, 0x20, 0, 8, 0, 1, 0xa1, 0x47, 0xe1, 0x12, 0xa6, 0x43]);
        for length in 0..whole.len() {
            assert_eq!(answer(&whole[..length], &ID), None);
        }
        assert_eq!(answer(&packet(&[0, 0x20, 0xff, 0xff, 0, 1]), &ID), None);
        assert_eq!(answer(&packet(&[0, 0x20, 0, 3, 0, 1, 2]), &ID), None);
        // IPv6
        assert_eq!(
            answer(&packet(&[0, 0x20, 0, 8, 0, 2, 1, 1, 1, 1, 1, 1]), &ID),
            None
        );
    }

    #[test]
    fn promises_only_what_all_saw() {
        let a = |text: &str| text.parse::<SocketAddrV4>().unwrap();
        assert_eq!(agreed(&[]), None);
        assert_eq!(agreed(&[a("8.8.8.8:5")]), Some(a("8.8.8.8:5")));
        assert_eq!(agreed(&[a("8.8.8.8:5"), a("8.8.8.8:5")]), Some(a("8.8.8.8:5")));
        assert_eq!(agreed(&[a("8.8.8.8:5"), a("8.8.8.8:6")]), None);
        for private in [
            "10.1.1.1",
            "192.168.1.1",
            "100.64.0.1",
            "127.0.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "172.27.1.1",
        ] {
            assert_eq!(agreed(&[a(&format!("{private}:5"))]), None);
        }
    }

    #[test]
    fn a_second_copy_changes_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("address");
        write(&file, Some("8.8.8.8:5".parse().unwrap()));
        let first = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        assert!(hold(first.local_addr().unwrap().port(), &file, &mut None).is_err());
        assert!(file.exists());
    }

    #[test]
    fn writes_and_removes() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("address");
        write(&file, Some("8.8.8.8:5".parse().unwrap()));
        write(&file, Some("8.8.8.8:6".parse().unwrap()));
        assert_eq!(fs::read_to_string(&file).unwrap(), "8.8.8.8:6\n");
        write(&file, None);
        write(&file, None);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
        assert!(
            parse("4236=C:/x").is_ok()
                && parse("0=x").is_err()
                && parse("x").is_err()
                && parse("5=").is_err()
        );
    }
}
