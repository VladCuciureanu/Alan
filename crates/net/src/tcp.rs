//! Just enough TCP to answer name questions: short connections from this device's own system.

use std::{
    collections::HashMap,
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use alan_core::dns::{NAME_SERVER, Names};
use etherparse::{PacketBuilder, TcpSlice};

use crate::util::random;

const MAX_CONNECTIONS: usize = 32;
const IDLE: Duration = Duration::from_secs(10);
const WINDOW: u16 = 2048;
const MAX_QUESTION: usize = 512;

struct Connection {
    /// The next byte that we expect, and the next one that we send.
    theirs: u32,
    ours: u32,
    /// Sent and not yet confirmed; ends before `ours`.
    waiting: Vec<u8>,
    question: Vec<u8>,
    closing: bool,
    last: Instant,
}

/// Connections by the other side's port: there is one other side, the system.
#[derive(Default)]
pub struct Responder(HashMap<u16, Connection>);

#[derive(Default)]
struct Flags {
    syn: bool,
    fin: bool,
    rst: bool,
}

impl Responder {
    pub fn answer(&mut self, tcp: &TcpSlice, me: Ipv4Addr, names: &Names, now: Instant) -> Vec<Vec<u8>> {
        let port = tcp.source_port();
        let seq = tcp.sequence_number();
        let segment = |flags, seq, ack, payload: &[u8]| segment(me, port, flags, seq, ack, payload);
        self.0.retain(|_, c| now.saturating_duration_since(c.last) < IDLE);

        if tcp.rst() {
            self.0.remove(&port);
            return Vec::new();
        }
        if tcp.syn() {
            let known = self.0.get(&port).filter(|c| c.theirs == seq.wrapping_add(1));
            let start = match known {
                Some(c) => c.ours.wrapping_sub(1),
                None if self.0.len() < MAX_CONNECTIONS => u32::from_le_bytes(random()),
                None => return Vec::new(),
            };
            let connection = Connection {
                theirs: seq.wrapping_add(1),
                ours: start.wrapping_add(1),
                waiting: Vec::new(),
                question: Vec::new(),
                closing: false,
                last: now,
            };
            self.0.insert(port, connection);
            let syn = Flags {
                syn: true,
                ..Flags::default()
            };
            return vec![segment(syn, start, seq.wrapping_add(1), b"")];
        }
        let Some(c) = self.0.get_mut(&port) else {
            let rst = Flags {
                rst: true,
                ..Flags::default()
            };
            return vec![segment(rst, tcp.acknowledgment_number(), seq, b"")];
        };
        c.last = now;
        if c.closing && tcp.ack() && tcp.acknowledgment_number() == c.ours.wrapping_add(1) {
            self.0.remove(&port); // our FIN is confirmed, and all before it
            return Vec::new();
        }
        let unconfirmed = c.ours.wrapping_sub(tcp.acknowledgment_number()) as usize;
        if tcp.ack() && unconfirmed <= c.waiting.len() {
            c.waiting.drain(..c.waiting.len() - unconfirmed);
        }

        let payload = tcp.payload();
        if payload.is_empty() && !tcp.fin() {
            return Vec::new();
        }
        if seq == c.theirs && !c.closing {
            c.theirs = seq.wrapping_add(payload.len() as u32);
            c.question.extend_from_slice(payload);
            while let Some((question, rest)) = take_question(&c.question) {
                let answer = names.answer(question).unwrap_or_default();
                c.question = rest.to_vec();
                c.waiting.extend((answer.len() as u16).to_be_bytes());
                c.ours = c.ours.wrapping_add(answer.len() as u32 + 2);
                c.waiting.extend(answer);
            }
            let too_much = c.question.len() > MAX_QUESTION + 2 || c.waiting.len() > usize::from(WINDOW);
            if too_much {
                let (ours, theirs) = (c.ours, c.theirs);
                self.0.remove(&port);
                let rst = Flags {
                    rst: true,
                    ..Flags::default()
                };
                return vec![segment(rst, ours, theirs, b"")];
            }
            if tcp.fin() {
                c.theirs = c.theirs.wrapping_add(1);
                c.closing = true;
            }
        }
        // Also after a repeated segment: then what we sent before was lost.
        let first = c.ours.wrapping_sub(c.waiting.len() as u32);
        let fin = Flags {
            fin: c.closing,
            ..Flags::default()
        };
        // Nothing follows our FIN, so its number needs no memory.
        vec![segment(fin, first, c.theirs, &c.waiting)]
    }
}

fn take_question(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, rest) = bytes.split_first_chunk::<2>()?;
    rest.split_at_checked(usize::from(u16::from_be_bytes(*length)))
}

fn segment(to: Ipv4Addr, port: u16, flags: Flags, seq: u32, ack: u32, payload: &[u8]) -> Vec<u8> {
    let mut builder = PacketBuilder::ipv4(NAME_SERVER.octets(), to.octets(), 64)
        .tcp(53, port, seq, WINDOW)
        .ack(ack);
    if flags.syn {
        builder = builder.syn();
    }
    if flags.fin {
        builder = builder.fin();
    }
    if flags.rst {
        builder = builder.rst();
    }
    if !payload.is_empty() {
        builder = builder.psh();
    }
    let mut packet = Vec::with_capacity(builder.size(payload.len()));
    builder
        .write(&mut packet, payload)
        .expect("a Vec takes everything");
    packet
}

#[cfg(test)]
mod tests {
    use etherparse::{SlicedPacket, TransportSlice};

    use super::*;

    const ME: Ipv4Addr = Ipv4Addr::new(10, 213, 1, 1);
    const QUERY: &[u8] = b"\0\x1b\x12\x34\x01\0\0\x01\0\0\0\0\0\0\x04nope\x04alan\0\0\x01\0\x01";

    struct Client {
        server: Responder,
        now: Instant,
        /// Our next number and theirs.
        seq: u32,
        ack: u32,
    }

    struct Got {
        syn: bool,
        fin: bool,
        rst: bool,
        seq: u32,
        ack: u32,
        payload: Vec<u8>,
    }

    impl Client {
        fn new() -> Self {
            Client {
                server: Responder::default(),
                now: Instant::now(),
                seq: 100,
                ack: 0,
            }
        }

        fn send(
            &mut self,
            change: impl FnOnce(
                etherparse::PacketBuilderStep<etherparse::TcpHeader>,
            ) -> etherparse::PacketBuilderStep<etherparse::TcpHeader>,
            payload: &[u8],
        ) -> Vec<Got> {
            let builder =
                PacketBuilder::ipv4(ME.octets(), NAME_SERVER.octets(), 64).tcp(4000, 53, self.seq, 1000);
            let mut packet = Vec::new();
            change(builder).write(&mut packet, payload).unwrap();
            let parsed = SlicedPacket::from_ip(&packet).unwrap();
            let Some(TransportSlice::Tcp(tcp)) = parsed.transport else {
                panic!()
            };
            let answers = self.server.answer(&tcp, ME, &Names::default(), self.now);
            answers
                .iter()
                .map(|a| {
                    let parsed = SlicedPacket::from_ip(a).unwrap();
                    let Some(TransportSlice::Tcp(t)) = parsed.transport else {
                        panic!()
                    };
                    Got {
                        syn: t.syn(),
                        fin: t.fin(),
                        rst: t.rst(),
                        seq: t.sequence_number(),
                        ack: t.acknowledgment_number(),
                        payload: t.payload().to_vec(),
                    }
                })
                .collect()
        }

        fn connect(&mut self) {
            let got = &self.send(|b| b.syn(), b"")[0];
            assert!(got.syn && got.ack == 101);
            (self.seq, self.ack) = (101, got.seq.wrapping_add(1));
            let ack = self.ack;
            assert!(self.send(|b| b.ack(ack), b"").is_empty());
        }
    }

    #[test]
    fn a_question_in_two_parts_and_a_repetition() {
        let mut c = Client::new();
        c.connect();
        let ack = c.ack;
        assert!(c.send(|b| b.ack(ack), &QUERY[..7])[0].payload.is_empty());
        c.seq += 7;
        let first = c.send(|b| b.ack(ack), &QUERY[7..]);
        assert_eq!(first[0].payload[2..6], [0x12, 0x34, 0x85, 0x83]);
        assert_eq!(first[0].seq, ack);
        let again = c.send(|b| b.ack(ack), &QUERY[7..]);
        assert_eq!((again[0].seq, &again[0].payload), (ack, &first[0].payload));

        c.seq += QUERY.len() as u32 - 7;
        let ack = ack.wrapping_add(first[0].payload.len() as u32);
        let end = c.send(|b| b.ack(ack).fin(), b"");
        assert!(end[0].fin && end[0].seq == ack && end[0].ack == c.seq + 1);
        c.seq += 1;
        assert!(c.send(|b| b.ack(ack.wrapping_add(1)), b"").is_empty());
        assert!(c.server.0.is_empty());
    }

    #[test]
    fn unknown_and_excessive_connections_end() {
        let mut c = Client::new();
        assert!(c.send(|b| b.ack(5), b"x")[0].rst);
        c.connect();
        let ack = c.ack;
        assert!(c.send(|b| b.ack(ack), &[0xff; 900])[0].rst);
        assert!(c.server.0.is_empty());
    }
}
