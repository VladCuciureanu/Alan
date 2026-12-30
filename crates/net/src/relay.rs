//! Picks the relay ourselves.
//!
//! The rooms' own relays come first, in the order of the signed list, while they can be reached; then those of their
//! front desks. Otherwise the nearest public one: iroh compares a relay's UDP answer with another one's slower HTTPS answer, so a near relay
//! whose UDP check fails can lose to one on another continent. We time a TCP connection to each and give iroh
//! only the one we chose.
//!
//! The UDP check also tells iroh our public address, which direct connections need. So the other public relays
//! are registered as well, under names that iroh does not accept as a home relay: it asks them for our address,
//! but carries no traffic through them.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use iroh::{Endpoint, RelayConfig, RelayMap, RelayMode, RelayUrl, Watcher};
use serde::Serialize;
use tokio::{net::TcpStream, sync::watch, task::JoinSet, time::timeout};
use tracing::info;

const TRIES: usize = 3;
const TRY_TIMEOUT: Duration = Duration::from_secs(2);
/// How often the connection to the home relay is looked at, and how often all relays are measured.
const LOOK: Duration = Duration::from_secs(5);
const RECHECK: Duration = Duration::from_secs(120);
/// The same for the rooms' own relays while none of them is in use.
const RECHECK_OWN: Duration = Duration::from_secs(20);
const HOME_TIMEOUT: Duration = Duration::from_secs(10);

/// The relay in use, for display.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Home {
    #[serde(skip)]
    pub url: RelayUrl,
    pub host: String,
    /// Whether it is one of the rooms' own.
    pub own: bool,
}

pub struct Relays {
    public: Vec<Arc<RelayConfig>>,
    /// The best first, with whether it is one of the rooms' own.
    preferred: Vec<(Arc<RelayConfig>, bool)>,
    home: Option<RelayUrl>,
    /// Accepted a TCP connection, but did not work as a relay.
    broken: Option<(RelayUrl, Instant)>,
    shown: watch::Sender<Option<Home>>,
}

impl Relays {
    pub async fn measure(preferred: &[(RelayUrl, bool)], shown: watch::Sender<Option<Home>>) -> Self {
        let mut relays = Relays {
            public: RelayMode::Default.relay_map().relays(),
            preferred: configs(preferred),
            home: None,
            broken: None,
            shown,
        };
        relays.home = relays.choose().await;
        relays
    }

    /// Only the chosen relay, or iroh's own choice if none could be reached.
    pub fn mode(&self) -> RelayMode {
        match self.config(self.home.as_ref()) {
            Some(home) => RelayMode::Custom(RelayMap::from((*home).clone())),
            None => RelayMode::Default,
        }
    }

    /// Adds the address helpers, then follows changes: in the preferred relays, and in what can be reached.
    /// `hosted`: the port of the relay that runs here, if any.
    pub async fn follow(
        mut self,
        endpoint: Endpoint,
        preferred: impl Fn() -> Vec<(RelayUrl, bool)>,
        mut hosted: watch::Receiver<Option<u16>>,
    ) {
        if self.home.is_some() {
            self.add_helpers(&endpoint).await;
        }
        let mut last_check = Instant::now();
        let mut last_own_check = Instant::now();
        let mut here = false;
        let mut lost_since: Option<Instant> = None;
        while !endpoint.is_closed() {
            // Everybody measures too early for a relay that starts together with this device.
            let started = tokio::select! {
                () = tokio::time::sleep(LOOK) => false,
                Ok(_) = hosted.wait_for(Option::is_some), if !here => true,
            };
            here = hosted.borrow_and_update().is_some();
            let status = endpoint.home_relay_status().get();
            if status.iter().any(|s| s.is_connected()) {
                lost_since = None;
                self.show(self.home());
            } else {
                lost_since.get_or_insert_with(Instant::now);
                self.show(None);
            }
            let lost = lost_since.is_some_and(|since| since.elapsed() > HOME_TIMEOUT);
            let new = configs(&preferred());
            let changed = new != self.preferred;
            if !lost && !changed && !started && last_check.elapsed() < RECHECK {
                if !self.uses_own() && last_own_check.elapsed() > RECHECK_OWN {
                    last_own_check = Instant::now();
                    let best = self.first_preferred().await;
                    if best.is_some() && best != self.home {
                        self.switch(&endpoint, best).await;
                    }
                }
                continue;
            }
            self.preferred = new;
            if changed || started {
                self.broken = None;
            }
            self.broken = match self.home.clone() {
                // One that is only gone may be back at any time.
                Some(home) if lost => connect_time(&home).await.map(|_| (home, Instant::now())),
                _ => self.broken.take().filter(|(_, at)| at.elapsed() < RECHECK),
            };
            let best = self.choose().await;
            if best.is_some() && best != self.home {
                self.switch(&endpoint, best).await;
            }
            last_check = Instant::now();
            lost_since = None;
        }
    }

    /// The first of the preferred relays that can be reached, else the nearest public one.
    async fn choose(&self) -> Option<RelayUrl> {
        match self.first_preferred().await {
            Some(preferred) => Some(preferred),
            None => nearest(&measure(&self.usable(&self.public)).await, self.home.as_ref()),
        }
    }

    async fn first_preferred(&self) -> Option<RelayUrl> {
        let all: Vec<_> = self.preferred.iter().map(|(r, _)| r.clone()).collect();
        let reached = measure(&self.usable(&all)).await;
        let mut all = all.iter().map(|r| &r.url);
        all.find(|url| reached.iter().any(|(reached, _)| reached == *url))
            .cloned()
    }

    fn usable(&self, relays: &[Arc<RelayConfig>]) -> Vec<Arc<RelayConfig>> {
        let broken = self.broken.as_ref().map(|(url, _)| url);
        relays
            .iter()
            .filter(|r| Some(&r.url) != broken)
            .cloned()
            .collect()
    }

    fn uses_own(&self) -> bool {
        self.home
            .as_ref()
            .is_some_and(|home| self.preferred.iter().any(|(r, own)| *own && r.url == *home))
    }

    async fn switch(&mut self, endpoint: &Endpoint, new: Option<RelayUrl>) {
        let Some(config) = self.config(new.as_ref()) else {
            return;
        };
        // iroh accepts a new home only while no helper answers faster than it.
        for relay in &self.public {
            endpoint.remove_relay(&helper_name(&relay.url)).await;
        }
        endpoint.insert_relay(config.url.clone(), config).await;
        if let Some(old) = std::mem::replace(&mut self.home, new)
            && Some(&old) != self.home.as_ref()
        {
            endpoint.remove_relay(&old).await;
        }
        for relay in self.public.iter().filter(|r| Some(&r.url) != self.home.as_ref()) {
            endpoint.remove_relay(&relay.url).await; // present if iroh had to choose at the start
        }
        self.add_helpers(endpoint).await;
    }

    async fn add_helpers(&self, endpoint: &Endpoint) {
        let start = Instant::now();
        while endpoint.addr().relay_urls().next() != self.home.as_ref() && start.elapsed() < HOME_TIMEOUT {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let home = self.home();
        if let Some(Home { host, own, .. }) = &home {
            info!("relay: {host} ({})", if *own { "own" } else { "public" });
        }
        self.show(home);
        for relay in self.public.iter().filter(|r| Some(&r.url) != self.home.as_ref()) {
            endpoint
                .insert_relay(helper_name(&relay.url), relay.clone())
                .await;
        }
    }

    fn show(&self, new: Option<Home>) {
        self.shown.send_if_modified(|old| {
            let changed = *old != new;
            *old = new;
            changed
        });
    }

    fn home(&self) -> Option<Home> {
        self.home.as_ref().map(|home| Home {
            url: home.clone(),
            host: host(home).into(),
            own: self.uses_own(),
        })
    }

    fn config(&self, url: Option<&RelayUrl>) -> Option<Arc<RelayConfig>> {
        self.preferred
            .iter()
            .map(|(r, _)| r)
            .chain(&self.public)
            .find(|r| Some(&r.url) == url)
            .cloned()
    }
}

/// These offer no UDP check: the public ones tell us our address.
fn configs(relays: &[(RelayUrl, bool)]) -> Vec<(Arc<RelayConfig>, bool)> {
    relays
        .iter()
        .map(|(url, own)| (Arc::new(RelayConfig::new(url.clone(), None)), *own))
        .collect()
}

fn host(url: &RelayUrl) -> &str {
    url.host_str().unwrap_or_default().trim_end_matches('.')
}

/// Only a key in iroh's table; it is never looked up or dialled.
fn helper_name(url: &RelayUrl) -> RelayUrl {
    let name = format!("https://address-only.{}.invalid", host(url));
    name.parse().expect("a host name stays valid with more labels")
}

type Measured = Vec<(RelayUrl, Duration)>;

async fn measure(relays: &[Arc<RelayConfig>]) -> Measured {
    let mut running = JoinSet::new();
    for relay in relays {
        let url = relay.url.clone();
        running.spawn(async move { Some((url.clone(), connect_time(&url).await?)) });
    }
    running.join_all().await.into_iter().flatten().collect()
}

/// The fastest of a few TCP connections, without the name lookup.
async fn connect_time(url: &RelayUrl) -> Option<Duration> {
    let port = url.port_or_known_default()?;
    let lookup = tokio::net::lookup_host((host(url), port));
    let address = timeout(TRY_TIMEOUT, lookup)
        .await
        .ok()?
        .ok()?
        .find(|a| a.is_ipv4())?;
    let mut best = None;
    for _ in 0..TRIES {
        let start = Instant::now();
        if let Ok(Ok(_)) = timeout(TRY_TIMEOUT, TcpStream::connect(address)).await {
            let time = start.elapsed();
            best = Some(best.map_or(time, |b: Duration| b.min(time)));
        }
    }
    best
}

/// Keeps the current relay unless another one is faster by a third, so that equal ones do not alternate.
fn nearest(measured: &Measured, current: Option<&RelayUrl>) -> Option<RelayUrl> {
    let (best, time) = measured.iter().min_by_key(|(_, time)| *time)?;
    match measured.iter().find(|(url, _)| Some(url) == current) {
        Some((url, now)) if *time * 3 > *now * 2 => Some(url.clone()),
        _ => Some(best.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(list: &[(&str, u64)]) -> Measured {
        let url = |name: &str| format!("https://{name}.example").parse().unwrap();
        list.iter()
            .map(|(name, t)| (url(name), Duration::from_millis(*t)))
            .collect()
    }

    fn pick(list: &[(&str, u64)], current: Option<&str>) -> Option<String> {
        let current = current.map(|c| format!("https://{c}.example").parse().unwrap());
        nearest(&ms(list), current.as_ref()).map(|url| host(&url).replace(".example", ""))
    }

    #[test]
    fn picks_the_nearest_and_changes_only_for_a_reason() {
        assert_eq!(pick(&[("us", 131), ("eu", 31)], None).as_deref(), Some("eu"));
        assert_eq!(
            pick(&[("us", 131), ("eu", 31)], Some("us")).as_deref(),
            Some("eu")
        );
        assert_eq!(pick(&[("a", 30), ("b", 35)], Some("b")).as_deref(), Some("b"));
        assert_eq!(pick(&[("us", 131)], Some("eu")).as_deref(), Some("us"));
        assert_eq!(pick(&[], Some("eu")), None);
    }

    #[test]
    fn helpers_have_other_names() {
        for relay in RelayMode::Default.relay_map().relays::<Vec<_>>() {
            assert_ne!(helper_name(&relay.url), relay.url);
        }
    }

    /// Needs the internet: `cargo test -- --ignored`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn switches_while_running_and_keeps_the_address() {
        use iroh::endpoint::presets;
        let mut relays = Relays::measure(&[], watch::Sender::new(None)).await;
        let best = relays.home.clone();
        relays.home = relays
            .public
            .iter()
            .map(|r| r.url.clone())
            .find(|u| Some(u) != best.as_ref());
        let builder = Endpoint::builder(presets::N0).relay_mode(relays.mode());
        let endpoint = builder.bind().await.unwrap();
        relays.add_helpers(&endpoint).await;
        assert_eq!(endpoint.addr().relay_urls().next(), relays.home.as_ref());
        relays.switch(&endpoint, best.clone()).await;
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert_eq!(endpoint.addr().relay_urls().next(), best.as_ref());
        }
        assert!(endpoint.net_report().get().unwrap().global_v4.is_some());
    }
}
