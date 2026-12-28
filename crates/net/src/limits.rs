//! What strangers at the open port can use up: handshakes are counted for each source, and places go round.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use alan_core::Id;
use iroh::endpoint::IncomingAddr;
use tokio::sync::Notify;

use crate::util::{id_of, lock};

/// At once from one source, and then one more each `REFILL`. Friends in one house share an address, so members get
/// theirs back: see `Slot::of_member`.
const BURST: u32 = 30;
const REFILL: Duration = Duration::from_secs(1);
const RUNNING_PER_SOURCE: usize = 12;
const RUNNING_DIRECT: usize = 32;
const RUNNING_RELAYED: usize = 16;
/// An honest handshake is done by then, also through a relay.
const SURE_HANDSHAKE: Duration = Duration::from_secs(4);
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

/// A limited number of places. When all are taken, a newcomer gets the place of whoever has been there longest, as soon
/// as that one had it for the time that an honest one needs. So nobody can hold them all.
pub struct Places {
    most: usize,
    per_source: usize,
    sure: Duration,
    taken: Mutex<Vec<Arc<Taken>>>,
}

struct Taken {
    source: Source,
    since: Instant,
    lost: Notify,
}

/// Free again when it is dropped.
pub struct Place {
    all: Arc<Places>,
    taken: Arc<Taken>,
}

impl Places {
    pub fn new(most: usize, per_source: usize, sure: Duration) -> Arc<Self> {
        Arc::new(Places {
            most,
            per_source,
            sure,
            taken: Mutex::default(),
        })
    }

    pub fn enter(self: &Arc<Self>, source: Source, now: Instant) -> Option<Place> {
        let mut taken = lock(&self.taken);
        let of_source = |t: &&Arc<Taken>| t.source == source;
        let longest = if taken.iter().filter(of_source).count() >= self.per_source {
            taken.iter().filter(of_source).min_by_key(|t| t.since)
        } else if taken.len() >= self.most {
            taken.iter().min_by_key(|t| t.since)
        } else {
            None
        };
        if let Some(longest) = longest.cloned() {
            if now.saturating_duration_since(longest.since) < self.sure {
                return None;
            }
            longest.lost.notify_one();
            taken.retain(|t| !Arc::ptr_eq(t, &longest));
        }
        let new = Arc::new(Taken {
            source,
            since: now,
            lost: Notify::new(),
        });
        taken.push(new.clone());
        Some(Place {
            all: self.clone(),
            taken: new,
        })
    }
}

impl Place {
    /// Waits until somebody else has this place.
    pub async fn lost(&self) {
        self.taken.lost.notified().await;
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        lock(&self.all.taken).retain(|t| !Arc::ptr_eq(t, &self.taken));
    }
}

struct Usage {
    /// Handshakes that this source may still start, at the time `since`.
    left: u32,
    since: Instant,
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
    direct: Arc<Places>,
    relayed: Arc<Places>,
}

/// One handshake, and the connection that came of it.
pub struct Slot {
    all: Arc<Handshakes>,
    pub source: Source,
}

impl Handshakes {
    pub fn new() -> Arc<Self> {
        Arc::new(Handshakes {
            sources: Mutex::default(),
            direct: Places::new(RUNNING_DIRECT, RUNNING_PER_SOURCE, SURE_HANDSHAKE),
            relayed: Places::new(RUNNING_RELAYED, RUNNING_PER_SOURCE, SURE_HANDSHAKE),
        })
    }

    /// The place is for the handshake alone.
    pub fn start(self: &Arc<Self>, source: Source, now: Instant) -> Option<(Slot, Place)> {
        let mut sources = lock(&self.sources);
        if sources.len() >= MAX_SOURCES && !sources.contains_key(&source) {
            sources.retain(|_, u| {
                u.refill(now);
                u.left < BURST
            });
            if sources.len() >= MAX_SOURCES {
                return None;
            }
        }
        let usage = sources.entry(source).or_insert(Usage {
            left: BURST,
            since: now,
        });
        usage.refill(now);
        if usage.left == 0 {
            return None;
        }
        let group = match source {
            Source::Relayed(_) => &self.relayed,
            _ => &self.direct,
        };
        let place = group.enter(source, now)?;
        usage.left -= 1;
        let all = self.clone();
        Some((Slot { all, source }, place))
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
            all.start(v4(1), now).unwrap().0.of_member();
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

    #[tokio::test]
    async fn places_go_round() {
        const SURE: Duration = Duration::from_secs(2);
        let all = Places::new(4, 2, SURE);
        let start = Instant::now();
        let mut held: Vec<_> = (0..10).filter_map(|n| all.enter(v4(n / 5), start)).collect();
        assert_eq!(held.len(), 4);
        assert!(all.enter(v4(9), start + SURE / 2).is_none());
        // Whoever came first makes room, but not twice.
        let new = all.enter(v4(9), start + SURE).unwrap();
        held[0].lost().await;
        assert!(
            tokio::time::timeout(Duration::from_millis(50), held[1].lost())
                .await
                .is_err()
        );
        // One source takes only its own places.
        assert!(all.enter(v4(1), start + SURE).is_some());
        held[2].lost().await;
        drop(held.remove(0));
        drop((held, new));
        assert_eq!(lock(&all.taken).len(), 0);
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
