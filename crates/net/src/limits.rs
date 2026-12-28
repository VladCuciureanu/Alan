//! What strangers at the open port can use up: handshakes are counted for each source.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use alan_core::Id;
use iroh::endpoint::IncomingAddr;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::util::{id_of, lock};

/// At once from one source, and then one more each `REFILL`. Friends in one house share an address, so members get
/// theirs back: see `Slot::of_member`.
const BURST: u32 = 30;
const REFILL: Duration = Duration::from_secs(1);
const RUNNING_PER_SOURCE: u32 = 12;
const RUNNING_DIRECT: usize = 32;
const RUNNING_RELAYED: usize = 16;
const MAX_SOURCES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    V4([u8; 4]),
    /// One customer of an internet provider has a whole /64.
    V6([u8; 8]),
    /// The relay has checked this id.
    Relayed(Id),
}

impl Source {
    pub fn of(address: &IncomingAddr) -> Option<Self> {
        match address {
            IncomingAddr::Ip(a) => match a.ip().to_canonical() {
                IpAddr::V4(ip) => Some(Source::V4(ip.octets())),
                IpAddr::V6(ip) => ip.octets().first_chunk().map(|net| Source::V6(*net)),
            },
            IncomingAddr::Relay { endpoint_id, .. } => Some(Source::Relayed(id_of(endpoint_id))),
            _ => None,
        }
    }
}

struct Usage {
    /// Handshakes that this source may still start, at the time `since`.
    left: u32,
    since: Instant,
    running: u32,
}

impl Usage {
    fn refill(&mut self, now: Instant) {
        let more = (now.saturating_duration_since(self.since).as_secs() / REFILL.as_secs()) as u32;
        if self.left.saturating_add(more) >= BURST {
            (self.left, self.since) = (BURST, now);
        } else {
            self.left += more;
            self.since += REFILL * more;
        }
    }
}

pub struct Handshakes {
    sources: Mutex<HashMap<Source, Usage>>,
    direct: Arc<Semaphore>,
    relayed: Arc<Semaphore>,
}

/// The right to run one handshake, until it is dropped.
pub struct Slot {
    all: Arc<Handshakes>,
    source: Source,
    _running: OwnedSemaphorePermit,
}

impl Handshakes {
    pub fn new() -> Arc<Self> {
        Arc::new(Handshakes {
            sources: Mutex::default(),
            direct: Arc::new(Semaphore::new(RUNNING_DIRECT)),
            relayed: Arc::new(Semaphore::new(RUNNING_RELAYED)),
        })
    }

    pub fn start(self: &Arc<Self>, source: Source, now: Instant) -> Option<Slot> {
        let mut sources = lock(&self.sources);
        if sources.len() >= MAX_SOURCES && !sources.contains_key(&source) {
            sources.retain(|_, u| {
                u.refill(now);
                u.running > 0 || u.left < BURST
            });
            if sources.len() >= MAX_SOURCES {
                return None;
            }
        }
        let usage = sources.entry(source).or_insert(Usage {
            left: BURST,
            since: now,
            running: 0,
        });
        usage.refill(now);
        if usage.left == 0 || usage.running >= RUNNING_PER_SOURCE {
            return None;
        }
        let group = match source {
            Source::Relayed(_) => &self.relayed,
            _ => &self.direct,
        };
        let running = group.clone().try_acquire_owned().ok()?;
        usage.left -= 1;
        usage.running += 1;
        Some(Slot {
            all: self.clone(),
            source,
            _running: running,
        })
    }
}

impl Slot {
    /// The handshake was a member's, and does not count.
    pub fn of_member(self) {
        if let Some(usage) = lock(&self.all.sources).get_mut(&self.source) {
            usage.left = (usage.left + 1).min(BURST);
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(usage) = lock(&self.all.sources).get_mut(&self.source) {
            usage.running -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v4(n: u32) -> Source {
        Source::V4(n.to_be_bytes())
    }

    #[test]
    fn one_source_cannot_use_up_the_handshakes() {
        let all = Handshakes::new();
        let now = Instant::now();
        let held: Vec<_> = (0..100).filter_map(|_| all.start(v4(1), now)).collect();
        assert_eq!(held.len(), 12);
        assert!(all.start(v4(2), now).is_some());
        drop(held);
        let started = (0..100).filter(|_| all.start(v4(1), now).is_some()).count();
        assert_eq!(started, 18);
        let later = now + Duration::from_secs(2);
        let started = (0..100).filter(|_| all.start(v4(1), later).is_some()).count();
        assert_eq!(started, 2);
    }

    #[test]
    fn members_behind_one_address_do_not_lock_each_other_out() {
        let all = Handshakes::new();
        let now = Instant::now();
        for _ in 0..200 {
            all.start(v4(1), now).unwrap().of_member();
        }
    }

    #[test]
    fn many_sources_leave_the_relayed_ones_their_share() {
        let all = Handshakes::new();
        let now = Instant::now();
        let direct: Vec<_> = (0..1000).filter_map(|n| all.start(v4(n), now)).collect();
        assert_eq!(direct.len(), 32);
        assert!(all.start(Source::Relayed(Id::from_bytes([1; 32])), now).is_some());
    }

    #[test]
    fn the_table_does_not_grow_without_end() {
        let all = Handshakes::new();
        let now = Instant::now();
        for n in 0..10_000 {
            drop(all.start(v4(n), now));
        }
        assert_eq!(lock(&all.sources).len(), MAX_SOURCES);
        assert!(all.start(v4(20_000), now).is_none());
        assert!(all.start(v4(20_000), now + REFILL).is_some());
    }
}
