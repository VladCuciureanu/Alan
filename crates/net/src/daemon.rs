//! Everything together: power, the network while it is on, and what goes wrong.

use std::{
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    path::{Path, PathBuf},
    pin::pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use alan_core::{Id, RootKeys};
use anyhow::{Context, Result};
use futures_util::future::join_all;
use iroh::{Endpoint, RelayMode, Watcher, endpoint::Builder};
use serde_json::{Value, json};
use tokio::{io::AsyncReadExt, sync::watch, time::timeout};
use tracing::{error, info, warn};

use crate::{
    adapter::{self, Adapter},
    book::Book,
    control::{Control, ControlError},
    firewall::Firewall,
    names::SystemNames,
    node::Node,
    relay::{Home, Relays},
    serve::{self, For},
    state::{Running, state},
    store::StoreError,
    sync::{Keeper, Trouble},
    util::lock,
    vault::Vault,
};

const TICK: Duration = Duration::from_millis(500);
const MEASURE: Duration = Duration::from_secs(6);
const CLOSE: Duration = Duration::from_secs(3);
const AGAIN: Duration = Duration::from_secs(5);
/// How long switching on waits for its port.
const PORT_WAIT: Duration = Duration::from_secs(10);
/// How often the file of [`External::File`] is read.
const LOOK: Duration = Duration::from_secs(5);
/// Longer than any IPv4 address with a port and a line end.
const LONGEST: u64 = 32;

/// An address under which others reach this device through a forwarded port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum External {
    At(SocketAddrV4),
    /// This port at the public address, whatever that is.
    Public(u16),
    /// Whatever stands in this file, which `alan-port` writes.
    File(PathBuf),
}

type OpenAdapter = dyn Fn(&Id, Ipv4Addr) -> Result<Adapter> + Send + Sync;

pub struct Options {
    /// Has the keys and what is on disk.
    pub vault: Arc<dyn Vault>,
    pub control: String,
    /// The public Alan key.
    pub alan: Option<Id>,
    /// The public key that signs addresses.
    pub address_key: Option<Id>,
    /// UDP port, 0 for any.
    pub port: u16,
    pub external: Vec<External>,
    /// iroh's settings without key and relays. Tests use one without the internet.
    pub endpoint: Box<dyn Fn() -> Builder + Send + Sync>,
    pub relays: bool,
    pub adapter: Box<OpenAdapter>,
    pub names: Box<dyn SystemNames>,
    pub firewall: Box<dyn Firewall>,
    /// Starts again after a problem, for devices that nobody looks at.
    pub persistent: bool,
}

#[derive(Clone)]
pub struct Daemon(Arc<Shared>);

struct Shared {
    options: Options,
    /// What is on disk cannot be used: only `hello` works.
    keeper: std::result::Result<Arc<Keeper>, String>,
    wanted: watch::Sender<bool>,
    power: watch::Sender<&'static str>,
    problem: Mutex<Option<(&'static str, String)>>,
    names_failed: AtomicBool,
    node: Mutex<Option<Node>>,
    relay: watch::Sender<Option<Home>>,
    state: watch::Sender<Arc<str>>,
    /// The connection that switched on.
    owner: Mutex<Option<u64>>,
}

/// An answer to the user: a code that programs know, and a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub code: String,
    pub message: String,
}

impl Failure {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Failure {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl From<alan_core::Refused> for Failure {
    fn from(e: alan_core::Refused) -> Self {
        Failure::new(e.code(), e.to_string())
    }
}

impl From<StoreError> for Failure {
    fn from(e: StoreError) -> Self {
        let code = match e {
            StoreError::Damaged(_) => "identity_damaged",
            StoreError::Refused(e) => return e.into(),
            _ => "storage",
        };
        Failure::new(code, e.to_string())
    }
}

impl From<ControlError> for Failure {
    fn from(e: ControlError) -> Self {
        let text = e.to_string();
        match e {
            ControlError::Down(_) => Failure::new("control_down", text),
            ControlError::Clock => Failure::new("clock_wrong", text),
            ControlError::Conflict(_) => Failure::new("conflict", text),
            ControlError::Refused { code, message } => Failure { code, message },
        }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for Failure {}

impl Daemon {
    /// Reads what is on disk. Damage is no error here: it is shown to the user. An error means that the options are
    /// wrong, or that the disk cannot be used.
    pub fn new(options: Options) -> Result<Self> {
        let keeper = match open(&options) {
            Ok(keeper) => Ok(Arc::new(keeper)),
            Err(e) => match e.downcast::<StoreError>() {
                Ok(StoreError::Damaged(path)) => {
                    let text = StoreError::Damaged(path).to_string();
                    error!("{text}");
                    Err(text)
                }
                Ok(other) => return Err(other.into()),
                Err(other) => return Err(other),
            },
        };
        let daemon = Daemon(Arc::new(Shared {
            options,
            keeper,
            wanted: watch::Sender::new(false),
            power: watch::Sender::new("off"),
            problem: Mutex::default(),
            names_failed: AtomicBool::new(false),
            node: Mutex::default(),
            relay: watch::Sender::new(None),
            state: watch::Sender::new("".into()),
            owner: Mutex::default(),
        }));
        daemon.show();
        Ok(daemon)
    }

    pub fn keeper(&self) -> std::result::Result<&Arc<Keeper>, Failure> {
        let damaged = |text: &String| Failure::new("identity_damaged", text);
        self.0.keeper.as_ref().map_err(damaged)
    }

    pub fn book(&self) -> Option<&Arc<Book>> {
        self.0.keeper.as_ref().ok().map(|k| &k.book)
    }

    /// Works in the background from now on, off at first.
    pub fn start(&self) {
        let daemon = self.clone();
        tokio::spawn(async move { tokio::join!(daemon.switch(), daemon.keep_showing()) });
    }

    /// Switches off, and waits a moment for it.
    pub async fn stop(&self) {
        self.off();
        let mut power = self.power();
        let _ = timeout(CLOSE + TICK * 2, power.wait_for(|p| *p == "off")).await;
    }

    /// Needs an address, so it can fail at once; later problems are in the state.
    pub async fn on(&self, owner: Option<u64>) -> std::result::Result<(), Failure> {
        self.ensure_address().await?;
        *lock(&self.0.owner) = owner;
        self.0.wanted.send_replace(true);
        Ok(())
    }

    pub fn off(&self) {
        *lock(&self.0.owner) = None;
        self.0.wanted.send_replace(false);
        if let Some(book) = self.book() {
            let _ = book.change_hosting(Vec::clear);
        }
    }

    /// A connection to the pipe has ended.
    pub fn gone(&self, connection: u64) {
        if *lock(&self.0.owner) == Some(connection) {
            info!("the window was closed: switching off");
            self.off();
        }
    }

    pub async fn ensure_address(&self) -> std::result::Result<(), Failure> {
        let keeper = self.keeper()?;
        if keeper.book.ip().is_none() {
            let address = keeper.note(keeper.control.register(None).await)?;
            keeper.book.registered(address)?;
        }
        Ok(())
    }

    pub fn power(&self) -> watch::Receiver<&'static str> {
        self.0.power.subscribe()
    }

    /// The `state` event as JSON.
    pub fn states(&self) -> watch::Receiver<Arc<str>> {
        self.0.state.subscribe()
    }

    pub fn stats(&self) -> Value {
        match &*lock(&self.0.node) {
            Some(node) => json!({"peers": node.status(), "dropped": node.dropped()}),
            None => json!({"peers": [], "dropped": {}}),
        }
    }

    async fn switch(&self) {
        let Ok(keeper) = &self.0.keeper else {
            return std::future::pending().await;
        };
        let mut wanted = self.0.wanted.subscribe();
        loop {
            let _ = wanted.wait_for(|on| *on).await;
            *lock(&self.0.problem) = None;
            self.set_power("starting");
            let result = self.network(keeper).await;
            *lock(&self.0.node) = None;
            self.0.relay.send_replace(None);
            self.set_power("off");
            if let Err(Failed(code, e)) = result {
                error!("{code}: {e:#}");
                *lock(&self.0.problem) = Some((code, format!("{e:#}")));
                if self.0.options.persistent {
                    let off = wanted.wait_for(|on| !*on);
                    let _ = timeout(AGAIN, off).await;
                } else {
                    self.off();
                }
            }
            self.show();
        }
    }

    fn set_power(&self, power: &'static str) {
        self.0.power.send_replace(power);
        self.show();
    }

    /// Runs until it is switched off.
    async fn network(&self, keeper: &Arc<Keeper>) -> std::result::Result<(), Failed> {
        let options = &self.0.options;
        let book = &keeper.book;
        let adapter_failed = |e| Failed("adapter_failed", e);
        let no_internet = |e| Failed("no_internet", e);
        let mut wanted = self.0.wanted.subscribe();
        let mut off = pin!(async move {
            let _ = wanted.wait_for(|on| !*on).await;
        });

        let ip = book
            .ip()
            .ok_or(Failed("control_down", anyhow::anyhow!("no address yet")))?;
        if let Some(name) = adapter::range_in_use() {
            let text = anyhow::anyhow!("the network {name:?} uses addresses of 10.213.0.0/16");
            return Err(Failed("range_in_use", text));
        }
        let mut builder = (options.endpoint)();
        if options.port != 0 {
            tokio::select! {
                free = wait_for_port(options.port) => free.map_err(|e| Failed("port_in_use", e))?,
                () = &mut off => return Ok(()),
            }
            let any = (Ipv4Addr::UNSPECIFIED, options.port);
            builder = builder.bind_addr(any).map_err(|e| no_internet(e.into()))?;
        }
        for external in &options.external {
            if let External::At(address) = external {
                builder = builder.external_addr((*address).into());
            }
        }
        let mut relays = None;
        if options.relays {
            let own = book.own_relays(None);
            let measuring = Relays::measure(&own, self.0.relay.clone());
            relays = tokio::select! {
                relays = timeout(MEASURE, measuring) => relays.ok(),
                () = &mut off => return Ok(()),
            };
        }
        let mode = match (&relays, options.relays) {
            (Some(relays), _) => relays.mode(),
            (None, true) => RelayMode::Default,
            (None, false) => RelayMode::Disabled,
        };
        let adapter = (options.adapter)(&book.me, ip).map_err(adapter_failed)?;
        // From here on, whatever ends this takes our rules out of the system.
        let _rules = SystemRules(options);
        let mut open = (book.hosted_ports(), None);
        if let Err(e) = options.firewall.set(&open.0, open.1) {
            warn!("the system's firewall: {e:#}");
        }
        let (to_system, home) = (adapter.to_system, self.0.relay.subscribe());
        let node = Node::bind(book.clone(), builder.relay_mode(mode), to_system, home).await;
        let node = node.map_err(no_internet)?;
        let endpoint = node.endpoint().clone();
        if let Err(e) = options.names.set() {
            warn!("names do not work: {e:#}");
            self.0.names_failed.store(true, Relaxed);
        }
        *lock(&self.0.node) = Some(node.clone());
        info!("on, address {ip}");
        self.set_power("on");

        let of_book = book.clone();
        // The port of the relay that runs here.
        let hosted = watch::Sender::new(None);
        let relaying = async {
            match relays {
                Some(relays) => {
                    relays
                        .follow(
                            endpoint.clone(),
                            move || of_book.own_relays(None),
                            hosted.subscribe(),
                        )
                        .await
                }
                None => std::future::pending().await,
            }
        };
        let external = async {
            let changing = options.external.iter().map(|e| advertise(&endpoint, e));
            join_all(changing).await;
            std::future::pending::<()>().await;
        };
        // Without waiting inside, so that it cannot be overtaken by switching off.
        let firewall = async {
            let (mut changed, mut relay) = (book.subscribe(), hosted.subscribe());
            loop {
                tokio::select! {
                    _ = changed.changed() => {}
                    _ = relay.changed() => {}
                }
                let new = (book.hosted_ports(), *relay.borrow_and_update());
                if new != open {
                    if let Err(e) = options.firewall.set(&new.0, new.1) {
                        warn!("the system's firewall: {e:#}");
                    }
                    open = new;
                }
            }
        };
        let result = tokio::select! {
            result = node.run(adapter.from_system) => result.map_err(adapter_failed),
            _ = async {
                tokio::join!(
                    relaying,
                    external,
                    firewall,
                    keeper.follow(),
                    keeper.do_duties(),
                    host_relay(book, &hosted)
                )
            } => Ok(()),
            () = &mut off => Ok(()),
        };
        self.set_power("stopping");
        drop(endpoint);
        *lock(&self.0.node) = None;
        node.close(CLOSE).await;
        self.0.names_failed.store(false, Relaxed);
        info!("off");
        result
    }

    /// At most twice a second.
    async fn keep_showing(&self) {
        let mut tick = tokio::time::interval(TICK);
        loop {
            tick.tick().await;
            if let Some(book) = self.book() {
                book.refresh();
            }
            self.show();
        }
    }

    pub(crate) fn show(&self) {
        let node = lock(&self.0.node).clone();
        let mut running = Running {
            power: *self.0.power.borrow(),
            problem: None,
            relay: self.0.relay.borrow().clone(),
            peers: node.as_ref().map(Node::status).unwrap_or_default(),
        };
        running.problem = self.problem(&running, node.as_ref());
        let mut new = state(self.book().map(|b| &**b), &running);
        new["event"] = "state".into();
        let new = new.to_string();
        self.0.state.send_if_modified(|old| {
            let changed = **old != *new;
            if changed {
                *old = new.into();
            }
            changed
        });
    }

    /// The most important one.
    fn problem(&self, running: &Running, node: Option<&Node>) -> Option<(&'static str, String)> {
        let keeper = match &self.0.keeper {
            Ok(keeper) => keeper,
            Err(text) => return Some(("identity_damaged", text.clone())),
        };
        if let Some(problem) = &*lock(&self.0.problem) {
            return Some(problem.clone());
        }
        if running.power != "on" {
            return None;
        }
        let trouble = keeper.trouble();
        if trouble == Some(Trouble::Clock) {
            return Some(("clock_wrong", ControlError::Clock.to_string()));
        }
        if node.is_some_and(Node::met_newer_protocol) {
            return Some(("update_needed", "another member has a newer Alan".into()));
        }
        if let Some(Trouble::Down(why)) = trouble {
            let alone = self.0.options.relays && running.relay.is_none() && running.peers.is_empty();
            let code = if alone { "no_internet" } else { "control_down" };
            return Some((code, why));
        }
        let bypassed = self.0.names_failed.load(Relaxed);
        bypassed.then(|| {
            (
                "name_lookup_bypassed",
                "the system does not ask Alan for .alan names".into(),
            )
        })
    }
}

struct Failed(&'static str, anyhow::Error);

struct SystemRules<'a>(&'a Options);

impl Drop for SystemRules<'_> {
    fn drop(&mut self) {
        self.0.names.clear();
        self.0.firewall.clear();
    }
}

fn open(options: &Options) -> Result<Keeper> {
    let loaded = options.vault.load()?;
    // A damaged one is to be known now, not when it is needed.
    options.vault.has_alan_key()?;
    let Some(alan) = options.alan else {
        anyhow::bail!("the public Alan key is not known");
    };
    let Some(address) = options.address_key else {
        anyhow::bail!("the public address key is not known");
    };
    let control = Control::new(&options.control, loaded.device.clone())?;
    Ok(Keeper::new(
        Arc::new(Book::new(
            options.vault.clone(),
            loaded,
            RootKeys { alan, address },
        )?),
        control,
    ))
}

/// Another program may have the port, or for a moment an earlier run of ours.
async fn wait_for_port(port: u16) -> Result<()> {
    let start = Instant::now();
    loop {
        match UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)) {
            Ok(_) => return Ok(()),
            Err(e) if start.elapsed() > PORT_WAIT => {
                return Err(e).with_context(|| format!("UDP port {port} is in use"));
            }
            Err(_) => tokio::time::sleep(TICK).await,
        }
    }
}

/// Runs a relay here while the user wants one.
async fn host_relay(book: &Arc<Book>, running: &watch::Sender<Option<u16>>) {
    let mut changed = book.subscribe();
    let wanted = || {
        book.settings()
            .relay_host
            .filter(|r| r.on)
            .map(|r| serve::port_of(&r.url))
    };
    loop {
        changed.borrow_and_update();
        let port = wanted();
        let other = async { while wanted() == port && changed.changed().await.is_ok() {} };
        let Some(port) = port else {
            other.await;
            continue;
        };
        tokio::select! {
            () = other => {}
            result = serve::serve(book.clone(), For::OwnRooms, port, running) => {
                if let Err(e) = result {
                    warn!("relay: {e:#}");
                }
                tokio::time::sleep(AGAIN).await;
            }
        }
    }
}

/// Adds an address that can change, and follows it. iroh finds a forwarded port by itself only behind a NAT that uses
/// another port for every destination.
async fn advertise(endpoint: &Endpoint, external: &External) {
    let mut announced = None;
    match external {
        External::At(_) => {}
        External::Public(port) => {
            let mut reports = endpoint.net_report();
            loop {
                let ip = reports.get().and_then(|report| report.global_v4).map(|a| *a.ip());
                if let Some(ip) = ip {
                    announce(endpoint, &mut announced, Some(SocketAddrV4::new(ip, *port))).await;
                }
                if reports.updated().await.is_err() {
                    return;
                }
            }
        }
        External::File(file) => loop {
            announce(endpoint, &mut announced, address_in(file).await).await;
            tokio::time::sleep(LOOK).await;
        },
    }
}

async fn announce(endpoint: &Endpoint, announced: &mut Option<SocketAddrV4>, address: Option<SocketAddrV4>) {
    if *announced == address {
        return;
    }
    if let Some(old) = announced.take() {
        endpoint.remove_external_addr(&old.into()).await;
    }
    if let Some(new) = address {
        endpoint.add_external_addr(new.into()).await;
        info!("reachable from outside, port {}", new.port());
    } else {
        info!("no longer reachable from outside");
    }
    *announced = address;
}

/// `None` also where nobody has written it yet, or something else stands there.
async fn address_in(file: &Path) -> Option<SocketAddrV4> {
    let mut text = String::new();
    let file = tokio::fs::File::open(file).await.ok()?;
    file.take(LONGEST).read_to_string(&mut text).await.ok()?;
    text.trim().parse().ok().filter(|a: &SocketAddrV4| a.port() != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_an_address_and_nothing_else() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("address");
        assert_eq!(address_in(&file).await, None);
        for (text, expected) in [
            ("8.8.8.8:5\n", Some("8.8.8.8:5")),
            ("8.8.8.8:0", None),
            ("8.8.8.8", None),
            ("", None),
            ("[::1]:5", None),
        ] {
            std::fs::write(&file, text).unwrap();
            assert_eq!(
                address_in(&file).await,
                expected.map(|a| a.parse().unwrap()),
                "{text:?}"
            );
        }
        std::fs::write(&file, "8.8.8.8:5".repeat(1000)).unwrap();
        assert_eq!(address_in(&file).await, None);
    }
}
