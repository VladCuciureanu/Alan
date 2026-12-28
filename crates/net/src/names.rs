//! The name server at 10.213.0.53, and the rule that makes the system ask it for `.alan`.

use std::{fs, io, net::Ipv4Addr, path::PathBuf, process::Command, time::Instant};

use alan_core::dns::{NAME_SERVER, Names};
use anyhow::{Context, Result, ensure};
use etherparse::{PacketBuilder, SlicedPacket, TransportSlice};

use crate::tcp::Responder;

/// Answers packets with packets.
#[derive(Default)]
pub struct NameServer {
    tcp: Responder,
}

impl NameServer {
    /// `packet` has passed the filter: it comes from this device and goes to port 53 of the name server.
    pub fn answer(&mut self, packet: &[u8], me: Ipv4Addr, names: &Names, now: Instant) -> Vec<Vec<u8>> {
        let Ok(parsed) = SlicedPacket::from_ip(packet) else {
            return Vec::new();
        };
        match parsed.transport {
            Some(TransportSlice::Udp(udp)) => {
                let answer = names.answer(udp.payload());
                answer
                    .map(|a| udp_packet(me, udp.source_port(), &a))
                    .into_iter()
                    .collect()
            }
            Some(TransportSlice::Tcp(tcp)) => self.tcp.answer(&tcp, me, names, now),
            _ => Vec::new(),
        }
    }
}

fn udp_packet(to: Ipv4Addr, port: u16, payload: &[u8]) -> Vec<u8> {
    let builder = PacketBuilder::ipv4(NAME_SERVER.octets(), to.octets(), 64).udp(53, port);
    let mut packet = Vec::with_capacity(builder.size(payload.len()));
    builder
        .write(&mut packet, payload)
        .expect("a Vec takes everything");
    packet
}

/// Makes the system send questions about `.alan` to our name server.
pub trait SystemNames: Send + Sync {
    /// Called when the adapter is up. Also puts right what a crash left behind.
    fn set(&self) -> Result<()>;
    fn clear(&self);
}

/// Leaves the system alone.
pub struct NoSystemNames;

impl SystemNames for NoSystemNames {
    fn set(&self) -> Result<()> {
        Ok(())
    }

    fn clear(&self) {}
}

/// systemd-resolved, which sends only `.alan` to us. The rule disappears with the adapter.
pub struct Resolvectl;

impl SystemNames for Resolvectl {
    fn set(&self) -> Result<()> {
        let server = NAME_SERVER.to_string();
        for args in [
            ["dns", crate::adapter::NAME, &server],
            ["domain", crate::adapter::NAME, "~alan"],
        ] {
            let status = Command::new("resolvectl").args(args).status();
            ensure!(
                status.context("cannot run resolvectl")?.success(),
                "resolvectl failed"
            );
        }
        Ok(())
    }

    fn clear(&self) {}
}

/// A plain `/etc/resolv.conf`, as in containers. Our server comes first and refuses everything but `.alan`; the
/// C library then asks the next one.
pub struct ResolvConf(pub PathBuf);

const MARK: &str = "# alan";

impl ResolvConf {
    /// The file without our line. In place, as Docker mounts it: it cannot be replaced by another file.
    fn rewrite(&self, ours: Option<String>) -> io::Result<()> {
        let old = fs::read_to_string(&self.0)?;
        let others = old.lines().filter(|l| !l.ends_with(MARK)).map(String::from);
        let new: String = ours.into_iter().chain(others).map(|l| l + "\n").collect();
        if new != old {
            fs::write(&self.0, new)?;
        }
        Ok(())
    }
}

impl SystemNames for ResolvConf {
    fn set(&self) -> Result<()> {
        // glibc takes a comment only at the start of a line, but it ignores what follows the address.
        let ours = format!("nameserver {NAME_SERVER} {MARK}");
        self.rewrite(Some(ours)).context("cannot change resolv.conf")
    }

    fn clear(&self) {
        if let Err(e) = self.rewrite(None) {
            tracing::warn!("cannot restore resolv.conf: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolv_conf_is_changed_and_restored() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("resolv.conf");
        let original = "# made by Docker\nnameserver 127.0.0.11\noptions ndots:0\n";
        fs::write(&file, original).unwrap();
        let system = ResolvConf(file.clone());
        system.set().unwrap();
        system.set().unwrap(); // as after a crash
        let changed = fs::read_to_string(&file).unwrap();
        assert_eq!(changed, format!("nameserver 10.213.0.53 # alan\n{original}"));
        system.clear();
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
    }

    #[test]
    fn a_question_by_udp_gets_an_answer() {
        let me = Ipv4Addr::new(10, 213, 1, 1);
        let builder = PacketBuilder::ipv4(me.octets(), NAME_SERVER.octets(), 64).udp(5000, 53);
        let query = b"\x12\x34\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x04nope\x04alan\x00\x00\x01\x00\x01";
        let mut packet = Vec::new();
        builder.write(&mut packet, query).unwrap();
        let answers = NameServer::default().answer(&packet, me, &Names::default(), Instant::now());
        let parsed = SlicedPacket::from_ip(&answers[0]).unwrap();
        let Some(TransportSlice::Udp(udp)) = parsed.transport else {
            panic!("not UDP");
        };
        assert_eq!((udp.source_port(), udp.destination_port()), (53, 5000));
        assert_eq!(udp.payload()[..4], [0x12, 0x34, 0x85, 0x83]);
    }
}
