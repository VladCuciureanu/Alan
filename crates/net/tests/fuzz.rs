//! What programs on this PC may send to the name server.

use alan_core::dns::Names;
use alan_net::names::NameServer;
use etherparse::PacketBuilder;
use std::{
    net::Ipv4Addr,
    time::{Duration, Instant},
};
/// Raised by hand to look for longer.
const SECONDS: u64 = 5;

#[test]
fn hostile_name_server_input() {
    let me = Ipv4Addr::new(10, 213, 1, 1);
    let ns = [10, 213, 0, 53];
    let q = b"\0\x1b\x12\x34\x01\0\0\x01\0\0\0\0\0\0\x04nope\x04alan\0\0\x01\0\x01";
    let mut x = 0x9e3779b97f4a7c15u64;
    let mut r = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let (mut s, mut now) = (NameServer::default(), Instant::now());
    let (start, mut n, mut worst) = (Instant::now(), 0u64, 0);
    let mut seqs = [0u32; 8];
    while start.elapsed() < Duration::from_secs(SECONDS) {
        n += 1;
        now += Duration::from_millis(r() % 50);
        let mut body = q.repeat((r() % 60) as usize);
        for _ in 0..r() % 6 {
            if !body.is_empty() {
                let i = r() as usize % body.len();
                body[i] = r() as u8;
            }
        }
        if r() % 4 == 0 {
            body = vec![0; (r() % 60000) as usize];
        }
        let mut p = Vec::new();
        let c = (r() % 8) as usize;
        if r() % 3 == 0 {
            PacketBuilder::ipv4(me.octets(), ns, 64)
                .udp(4000, 53)
                .write(&mut p, body.get(2..).unwrap_or(&[]))
                .unwrap();
        } else {
            let seq = if r() % 8 == 0 { r() as u32 } else { seqs[c] };
            let mut b = PacketBuilder::ipv4(me.octets(), ns, 64).tcp(4000 + c as u16, 53, seq, 100);
            let f = r();
            let syn = f % 5 == 0;
            if syn {
                b = b.syn();
            }
            if f & 0x700 == 0 {
                b = b.fin();
            }
            if f & 0x7000 == 0 {
                b = b.rst();
            }
            if f & 0x30000 != 0 {
                b = b.ack(r() as u32);
            }
            b.write(&mut p, &body).unwrap();
            seqs[c] = seq.wrapping_add(body.len() as u32 + syn as u32);
        }
        let t = Instant::now();
        let out = s.answer(&p, me, &Names::default(), now);
        worst = worst.max(t.elapsed().as_millis());
        assert!(out.len() < 3);
    }
    println!("{n} packets, slowest {worst} ms");
    assert!(worst < 1000);
}
