//! The adapter's packets between both parts. The part with rights has the adapter.

use std::{io, net::Ipv4Addr};

use alan_net::adapter::{Adapter, QUEUE};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::mpsc,
};
use tracing::warn;

use crate::channel::{read_frame, write_frame};

const MOST: usize = u16::MAX as usize;

/// Whether the internet part may hand this to Windows: from Alan's network, to this device or to several. The packet
/// filter there is stricter; this holds even if somebody has taken that part over.
fn may_enter(packet: &[u8], me: Ipv4Addr) -> bool {
    let address = |at: usize| Some(Ipv4Addr::from(<[u8; 4]>::try_from(packet.get(at..at + 4)?).ok()?));
    let (Some(from), Some(to)) = (address(12), address(16)) else {
        return false;
    };
    let ours = |ip: Ipv4Addr| ip.octets()[..2] == [10, 213];
    let several = to.is_multicast() || to.is_broadcast() || to == Ipv4Addr::new(10, 213, 255, 255);
    packet[0] >> 4 == 4 && packet.len() >= 20 && ours(from) && from != me && (to == me || several)
}

/// For the part with rights: until either side ends, and then the adapter disappears.
pub async fn carry(adapter: Adapter, me: Ipv4Addr, pipe: impl AsyncRead + AsyncWrite) -> io::Result<()> {
    let Adapter {
        to_system,
        mut from_system,
    } = adapter;
    let (mut read, mut write) = tokio::io::split(pipe);
    let entering = async {
        let mut told = false;
        while let Some(packet) = read_frame(&mut read, MOST).await? {
            if may_enter(&packet, me) {
                if to_system.send(packet).await.is_err() {
                    break;
                }
            } else if !std::mem::replace(&mut told, true) {
                warn!("the internet part sent a packet that is not from Alan's network");
            }
        }
        Ok(())
    };
    let leaving = async {
        while let Some(packet) = from_system.recv().await {
            write_frame(&mut write, &packet).await?;
        }
        Ok(())
    };
    tokio::select! { r = entering => r, r = leaving => r }
}

/// For the internet part: what looks like an adapter there.
pub fn adapter(pipe: impl AsyncRead + AsyncWrite + Send + 'static) -> Adapter {
    let (to_system, mut leaving) = mpsc::channel::<Vec<u8>>(QUEUE);
    let (incoming, from_system) = mpsc::channel(QUEUE);
    let (mut read, mut write) = tokio::io::split(pipe);
    tokio::spawn(async move {
        let reading = async {
            while let Ok(Some(packet)) = read_frame(&mut read, MOST).await {
                if incoming.send(packet).await.is_err() {
                    return;
                }
            }
        };
        let writing = async {
            while let Some(packet) = leaving.recv().await {
                if write_frame(&mut write, &packet).await.is_err() {
                    return;
                }
            }
        };
        tokio::select! { () = reading => {}, () = writing => {} }
    });
    Adapter {
        to_system,
        from_system,
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::duplex;

    use super::*;

    const ME: Ipv4Addr = Ipv4Addr::new(10, 213, 1, 2);

    fn packet(from: [u8; 4], to: [u8; 4]) -> Vec<u8> {
        let mut packet = vec![0; 28];
        packet[0] = 0x45;
        packet[12..16].copy_from_slice(&from);
        packet[16..20].copy_from_slice(&to);
        packet
    }

    #[test]
    fn only_alans_network_enters() {
        let (friend, me) = ([10, 213, 7, 7], ME.octets());
        for to in [me, [255; 4], [10, 213, 255, 255], [239, 255, 255, 250]] {
            assert!(may_enter(&packet(friend, to), ME), "{to:?}");
        }
        for (from, to) in [
            ([192, 168, 1, 1], me),
            ([127, 0, 0, 1], me),
            ([8, 8, 8, 8], me),
            (me, me),
            (friend, [192, 168, 1, 5]),
            (friend, [127, 0, 0, 1]),
            (friend, [10, 213, 9, 9]),
        ] {
            assert!(!may_enter(&packet(from, to), ME), "{from:?} {to:?}");
        }
        let mut six = packet(friend, me);
        six[0] = 0x65;
        assert!(!may_enter(&six, ME));
        for length in 0..20 {
            assert!(!may_enter(&packet(friend, me)[..length], ME));
        }
    }

    #[tokio::test]
    async fn packets_go_both_ways_and_wrong_ones_are_left_out() {
        let (to_system, mut arrived) = mpsc::channel(8);
        let (system, from_system) = mpsc::channel(8);
        let (one, other) = duplex(4096);
        let real = Adapter {
            to_system,
            from_system,
        };
        let carrying = tokio::spawn(carry(real, ME, one));
        let mut inside = adapter(other);
        let good = packet([10, 213, 7, 7], ME.octets());
        for sent in [packet([8, 8, 8, 8], ME.octets()), good.clone()] {
            inside.to_system.send(sent).await.unwrap();
        }
        assert_eq!(arrived.recv().await.unwrap(), good);
        system.send(b"out".to_vec()).await.unwrap();
        assert_eq!(inside.from_system.recv().await.unwrap(), b"out");
        drop(inside);
        carrying.await.unwrap().unwrap();
        assert!(system.is_closed());
    }
}
