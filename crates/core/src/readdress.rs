//! Puts another address into a packet and corrects its checksums. A wrong checksum stays wrong.

use std::net::Ipv4Addr;

use crate::filter::Drop;

const IP_HEADER: usize = 20;
const IP_SUM: usize = 10;
const TCP: u8 = 6;
const UDP: u8 = 17;
const ICMP: u8 = 1;
/// The ICMP messages that quote the packet which they are about.
const QUOTING: [u8; 3] = [3, 11, 12];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Source,
    Destination,
}

impl End {
    fn other(self) -> Self {
        match self {
            End::Source => End::Destination,
            End::Destination => End::Source,
        }
    }

    /// Where it is in the header.
    fn at(self) -> usize {
        match self {
            End::Source => 12,
            End::Destination => 16,
        }
    }
}

/// `packet` is a whole IPv4 packet or fragment without options, as `filter` has checked it.
pub(crate) fn readdress(packet: &mut [u8], end: End, new: Ipv4Addr) -> Result<(), Drop> {
    let old = address(packet, end)?;
    if old == new {
        return Ok(());
    }
    if is_first(packet) && packet[9] == ICMP && packet.get(IP_HEADER).is_some_and(|t| QUOTING.contains(t)) {
        // These are short, and a quote in two parts could not be corrected.
        if packet[6] & 0x20 != 0 {
            return Err(Drop::Malformed);
        }
        let sender = address(packet, end.other())?;
        let message = &mut packet[IP_HEADER..];
        let quote = message.get(8..).ok_or(Drop::Malformed)?;
        // It went the other way.
        if quote.first() != Some(&0x45)
            || address(quote, end.other())? != old
            || address(quote, end)? != sender
        {
            return Err(Drop::Malformed);
        }
        let before = sum(&message[8..]);
        change(&mut message[8..], end.other(), new, true)?;
        let after = sum(&message[8..]);
        correct(message, 2, before, after);
    }
    change(packet, end, new, false)
}

/// In the header and its checksum, and in the checksum of TCP or UDP. A quote may end before that.
fn change(packet: &mut [u8], end: End, new: Ipv4Addr, quote: bool) -> Result<(), Drop> {
    let before = sum(&address(packet, end)?.octets());
    let after = sum(&new.octets());
    packet[end.at()..end.at() + 4].copy_from_slice(&new.octets());
    correct(packet, IP_SUM, before, after);
    if !is_first(packet) {
        return Ok(());
    }
    let at = match packet[9] {
        TCP => IP_HEADER + 16,
        UDP => IP_HEADER + 6,
        _ => return Ok(()),
    };
    if packet.len() < at + 2 {
        return quote.then_some(()).ok_or(Drop::Malformed);
    }
    // UDP without a checksum has 0, so that one which comes out as 0 is written in the other way.
    let udp = packet[9] == UDP;
    if udp && packet[at..at + 2] == [0, 0] {
        return Ok(());
    }
    correct(packet, at, before, after);
    if udp && packet[at..at + 2] == [0, 0] {
        packet[at..at + 2].copy_from_slice(&[0xff, 0xff]);
    }
    Ok(())
}

fn address(packet: &[u8], end: End) -> Result<Ipv4Addr, Drop> {
    let header = packet.get(..IP_HEADER).ok_or(Drop::Malformed)?;
    let mut octets = [0; 4];
    octets.copy_from_slice(&header[end.at()..end.at() + 4]);
    Ok(octets.into())
}

/// Whether this has the start of what the packet carries.
fn is_first(packet: &[u8]) -> bool {
    packet[6] & 0x1f == 0 && packet[7] == 0
}

/// RFC 1624: the checksum at `at`, after what it covers has changed its sum.
fn correct(packet: &mut [u8], at: usize, before: u16, after: u16) {
    let old = u16::from_be_bytes([packet[at], packet[at + 1]]);
    let new = !fold(u32::from(!old) + u32::from(!before) + u32::from(after));
    packet[at..at + 2].copy_from_slice(&new.to_be_bytes());
}

fn sum(bytes: &[u8]) -> u16 {
    let word = |pair: &[u8]| u32::from(pair[0]) << 8 | u32::from(*pair.get(1).unwrap_or(&0));
    // At most 32,768 words of 16 bits.
    fold(bytes.chunks(2).map(word).sum())
}

fn fold(mut sum: u32) -> u16 {
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    sum as u16
}

#[cfg(test)]
mod tests {
    use etherparse::{IpFragOffset, Ipv4Header, PacketBuilder, TcpSlice, UdpSlice};

    use super::*;

    const A: [u8; 4] = [10, 213, 7, 9];
    const B: [u8; 4] = [10, 213, 200, 1];
    const NEW: [u8; 4] = [10, 213, 33, 254];

    struct Random(u32);

    impl Random {
        fn next(&mut self) -> u32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            self.0 >> 8
        }
        fn ip(&mut self) -> [u8; 4] {
            [10, 213, self.next() as u8, self.next() as u8]
        }
        fn bytes(&mut self) -> Vec<u8> {
            (0..self.next() % 90).map(|_| self.next() as u8).collect()
        }
    }

    fn tcp(from: [u8; 4], to: [u8; 4], content: &[u8]) -> Vec<u8> {
        let mut p = Vec::new();
        let b = PacketBuilder::ipv4(from, to, 64).tcp(5000, 80, 7, 1000);
        b.syn().write(&mut p, content).unwrap();
        p
    }

    fn udp(from: [u8; 4], to: [u8; 4], content: &[u8]) -> Vec<u8> {
        let mut p = Vec::new();
        let b = PacketBuilder::ipv4(from, to, 64).udp(5000, 80);
        b.write(&mut p, content).unwrap();
        p
    }

    /// An error by `from`, about what `to` has sent.
    fn error(from: [u8; 4], to: [u8; 4], kind: u8, quote: &[u8]) -> Vec<u8> {
        let mut p = Vec::new();
        let b = PacketBuilder::ipv4(from, to, 64).icmpv4_raw(kind, 1, [0; 4]);
        b.write(&mut p, quote).unwrap();
        p
    }

    fn changed(packet: &[u8], end: End, new: [u8; 4]) -> Vec<u8> {
        let mut p = packet.to_vec();
        readdress(&mut p, end, new.into()).unwrap();
        p
    }

    /// The same bytes as if it had been made with the new address at once.
    #[test]
    fn it_is_as_if_made_with_the_new_address() {
        let mut r = Random(1);
        for _ in 0..20_000 {
            let (a, b, new, content) = (r.ip(), r.ip(), r.ip(), r.bytes());
            for make in [tcp, udp] {
                let packet = make(a, b, &content);
                assert_eq!(changed(&packet, End::Source, new), make(new, b, &content));
                assert_eq!(changed(&packet, End::Destination, new), make(a, new, &content));
            }
            // `b` answers with an error, and gets another address; then `a` does.
            for (make, kind) in [(tcp as fn(_, _, &[u8]) -> _, 3), (udp, 11), (udp, 12)] {
                let quote = |a, b| make(a, b, &content);
                let packet = error(b, a, kind, &quote(a, b));
                let expected = error(new, a, kind, &quote(a, new));
                assert_eq!(changed(&packet, End::Source, new), expected);
                let expected = error(b, new, kind, &quote(new, b));
                assert_eq!(changed(&packet, End::Destination, new), expected);
            }
        }
    }

    #[test]
    fn a_short_quote_and_one_of_a_later_part() {
        for (make, length) in [(tcp as fn(_, _, &[u8]) -> Vec<u8>, 28), (udp, 28), (udp, 20)] {
            let quote = |a, b| make(a, b, b"content")[..length].to_vec();
            let made = changed(&error(B, A, 3, &quote(A, B)), End::Source, NEW);
            assert_eq!(made, error(NEW, A, 3, &quote(A, NEW)));
        }
        let part = |b| fragments(&udp(A, b, &[7; 100]), 40)[1].clone();
        let made = changed(&error(B, A, 11, &part(B)), End::Source, NEW);
        assert_eq!(made, error(NEW, A, 11, &part(NEW)));
    }

    #[test]
    fn an_error_about_others_is_refused() {
        const OTHER: [u8; 4] = [10, 213, 5, 5];
        let refused = |packet: &[u8]| {
            let mut p = packet.to_vec();
            readdress(&mut p, End::Source, NEW.into()) == Err(Drop::Malformed)
        };
        assert!(!refused(&error(B, A, 3, &udp(A, B, b"x"))));
        for (from, to) in [(A, OTHER), (OTHER, B), (B, A), (B, B), (A, A)] {
            assert!(refused(&error(B, A, 3, &udp(from, to, b"x"))), "{from:?} {to:?}");
        }
        assert!(refused(&error(B, A, 3, &udp(A, B, b"x")[..19])));
        assert!(refused(&error(B, A, 3, b"")));
        let mut options = udp(A, B, b"x");
        options[0] = 0x46;
        assert!(refused(&error(B, A, 3, &options)));
        let in_parts = fragments(&error(B, A, 3, &udp(A, B, &[1; 90])), 48);
        assert!(refused(&in_parts[0]));
    }

    /// As a system would send it in parts of `size`.
    fn fragments(packet: &[u8], size: usize) -> Vec<Vec<u8>> {
        let (header, _) = Ipv4Header::from_slice(packet).unwrap();
        let parts: Vec<&[u8]> = packet[20..].chunks(size).collect();
        let part = |(n, content): (usize, &&[u8])| {
            let mut h = header.clone();
            h.more_fragments = n + 1 < parts.len();
            h.fragment_offset = IpFragOffset::try_new((n * size / 8) as u16).unwrap();
            h.set_payload_len(content.len()).unwrap();
            h.header_checksum = h.calc_header_checksum();
            let mut p = Vec::new();
            h.write_raw(&mut p).unwrap();
            p.extend_from_slice(content);
            p
        };
        parts.iter().enumerate().map(part).collect()
    }

    #[test]
    fn fragments_fit_together_again() {
        for make in [tcp, udp] {
            let content = [0x5a; 3000];
            let parts = fragments(&make(A, B, &content), 800);
            let expected = fragments(&make(NEW, B, &content), 800);
            let made: Vec<_> = parts.iter().map(|p| changed(p, End::Source, NEW)).collect();
            assert_eq!(made, expected);
        }
    }

    #[test]
    fn what_was_wrong_stays_wrong() {
        let mut none = udp(A, B, b"content");
        none[26..28].fill(0);
        assert_eq!(changed(&none, End::Source, NEW)[26..28], [0, 0]);

        let header = |p: &[u8]| {
            let (h, _) = Ipv4Header::from_slice(p).unwrap();
            h.header_checksum == h.calc_header_checksum()
        };
        let mut bad = tcp(A, B, b"content");
        bad[40] ^= 1;
        let made = changed(&bad, End::Source, NEW);
        let tcp_sum = |p: &[u8]| {
            let s = TcpSlice::from_slice(&p[20..]).unwrap();
            s.calc_checksum_ipv4(NEW, B).unwrap() == s.checksum()
        };
        assert!(header(&made) && !tcp_sum(&made));
        let mut bad = udp(A, B, b"content");
        bad[10] ^= 1;
        let made = changed(&bad, End::Source, NEW);
        let s = UdpSlice::from_slice(&made[20..]).unwrap();
        let expected = s.to_header().calc_checksum_ipv4_raw(NEW, B, s.payload()).unwrap();
        assert!(!header(&made) && expected == s.checksum());
        let mut bad = error(B, A, 3, &udp(A, B, b"content"));
        bad[24] ^= 1;
        let made = changed(&bad, End::Source, NEW);
        assert_ne!(sum(&made[20..]), 0xffff);
    }

    #[test]
    fn a_udp_checksum_never_becomes_none() {
        // Among all contents of two bytes, one gives 0.
        let zero = (0..=u16::MAX).find(|n| {
            let p = udp(NEW, B, &n.to_be_bytes());
            p[26..28] == [0xff, 0xff]
        });
        let content = zero.unwrap().to_be_bytes();
        let made = changed(&udp(A, B, &content), End::Source, NEW);
        assert_eq!(made, udp(NEW, B, &content));
    }

    #[test]
    fn anything_goes_in_without_a_panic() {
        let mut r = Random(3);
        for _ in 0..200_000 {
            let mut p = error(B, A, 3, &udp(A, B, b"x"));
            for _ in 0..3 {
                let at = r.next() as usize % p.len();
                p[at] = r.next() as u8;
            }
            p.truncate(r.next() as usize % (p.len() + 1));
            let _ = readdress(&mut p, End::Source, NEW.into());
            let _ = readdress(&mut p, End::Destination, NEW.into());
        }
    }
}
