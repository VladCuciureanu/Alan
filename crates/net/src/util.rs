use std::{
    sync::{Mutex, MutexGuard},
    time::{Instant, UNIX_EPOCH},
};

use alan_core::{Id, Secret, filter::Moment};
use iroh::{EndpointId, SecretKey};

pub fn unix_now() -> u64 {
    UNIX_EPOCH.elapsed().map_or(0, |t| t.as_secs())
}

pub fn now() -> Moment {
    Moment {
        unix: unix_now(),
        instant: Instant::now(),
    }
}

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("the system has random numbers");
    bytes
}

/// Random bytes for what `alan-core` seals.
pub fn fill(bytes: &mut [u8]) {
    getrandom::fill(bytes).expect("the system has random numbers");
}

pub fn new_secret() -> Secret {
    Secret::from_bytes(&random())
}

/// Between `from` and `to` milliseconds.
pub fn random_ms(from: u64, to: u64) -> std::time::Duration {
    std::time::Duration::from_millis(from + u64::from(u32::from_le_bytes(random())) % (to - from).max(1))
}

pub fn endpoint_id(id: &Id) -> Option<EndpointId> {
    EndpointId::from_bytes(id.as_bytes()).ok()
}

pub fn id_of(id: &EndpointId) -> Id {
    Id::from_bytes(*id.as_bytes())
}

pub fn endpoint_key(secret: &Secret) -> SecretKey {
    SecretKey::from_bytes(&secret.to_bytes())
}
