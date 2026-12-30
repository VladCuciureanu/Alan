//! Whole daemons in one process, joined by iroh over loopback without relays. Channels stand in for the adapters.
#![allow(dead_code)]

use std::{
    collections::BTreeSet,
    net::{Ipv4Addr, TcpListener, UdpSocket},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU16, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use alan_core::{
    Id, NewRoom, RootKeys, Secret, addresses::Address, envelope::Envelope, filter::Port, rooms::Rooms,
};
use alan_net::{
    adapter::{Adapter, QUEUE},
    book::{Book, From, Hosting},
    commands::{OURSELVES, Request},
    daemon::{Daemon, Failure, Options},
    firewall::Firewall,
    names::NoSystemNames,
    node::ALPN,
    store::{KeyFiles, KeyStore},
    util::{endpoint_id, endpoint_key, new_secret, unix_now},
    vault::{LocalVault, name_of_room_key},
};
use etherparse::PacketBuilder;
use iroh::{
    Endpoint, EndpointAddr,
    address_lookup::memory::MemoryLookup,
    endpoint::{Connection, QuicTransportConfig, VarInt, presets},
};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::mpsc;

pub const NOWHERE: &str = "http://127.0.0.1:9";

/// Of the tests' control service, as in crates/core's vectors.
pub fn address_key() -> Secret {
    Secret::from_bytes(&[0x31; 32])
}

pub fn address(of: &Id, ip: Ipv4Addr) -> Address {
    Address::sign(&address_key(), of, ip)
}

pub struct World {
    pub lookup: MemoryLookup,
    pub control: String,
    pub alan: Secret,
}

type Ends = Arc<Mutex<Option<(mpsc::Sender<Vec<u8>>, mpsc::Receiver<Vec<u8>>)>>>;

/// What the system's firewall was told; `None` when it has none of our rules.
#[derive(Clone, Default)]
#[allow(clippy::type_complexity)]
pub struct FakeFirewall(pub Arc<Mutex<Option<(BTreeSet<Port>, Option<u16>)>>>);

impl Firewall for FakeFirewall {
    fn set(&self, hosted: &BTreeSet<Port>, relay: Option<u16>) -> anyhow::Result<()> {
        *self.0.lock().unwrap() = Some((hosted.clone(), relay));
        Ok(())
    }

    fn clear(&self) {
        *self.0.lock().unwrap() = None;
    }
}

pub struct Device {
    pub firewall: FakeFirewall,
    pub daemon: Daemon,
    pub id: Id,
    pub folder: TempDir,
    pub address: std::net::SocketAddr,
    ends: Ends,
}

impl World {
    pub fn new(control: &str) -> Self {
        World {
            lookup: MemoryLookup::new(),
            control: control.into(),
            alan: Secret::from_bytes(&[2; 32]),
        }
    }

    pub fn device(&self, key: Secret) -> Device {
        self.device_in(tempfile::tempdir().unwrap(), key)
    }

    pub fn device_in(&self, folder: TempDir, key: Secret) -> Device {
        self.device_with(folder, key, 0)
    }

    /// `fixed`: as with `--port`, or 0.
    pub fn device_with(&self, folder: TempDir, key: Secret, fixed: u16) -> Device {
        let id = key.id();
        KeyFiles(folder.path().into()).write("device", &key).unwrap();
        let port = match fixed {
            0 => free_port(),
            fixed => fixed,
        };
        let address = (Ipv4Addr::LOCALHOST, port).into();
        self.lookup
            .add_endpoint_info(EndpointAddr::new(endpoint_id(&id).unwrap()).with_ip_addr(address));
        let ends = Ends::default();
        let firewall = FakeFirewall::default();
        let (lookup, of_adapter) = (self.lookup.clone(), ends.clone());
        let keys = Arc::new(KeyFiles(folder.path().into()));
        let daemon = Daemon::new(Options {
            vault: Arc::new(LocalVault::open(folder.path(), keys).unwrap()),
            control: self.control.clone(),
            alan: Some(self.alan.id()),
            address_key: Some(address_key().id()),
            port: fixed,
            external: vec![],
            endpoint: Box::new(move || {
                let builder = Endpoint::builder(presets::Minimal)
                    .clear_ip_transports()
                    .address_lookup(lookup.clone());
                match fixed {
                    0 => builder.bind_addr(address).unwrap(),
                    _ => builder,
                }
            }),
            relays: false,
            adapter: Box::new(move |_, _| {
                let (to_system, system_gets) = mpsc::channel(QUEUE);
                let (system_sends, from_system) = mpsc::channel(QUEUE);
                *of_adapter.lock().unwrap() = Some((system_sends, system_gets));
                Ok(Adapter {
                    to_system,
                    from_system,
                })
            }),
            names: Box::new(NoSystemNames),
            firewall: Box::new(firewall.clone()),
            persistent: false,
        })
        .unwrap();
        daemon.start();
        Device {
            firewall,
            daemon,
            id,
            folder,
            address,
            ends,
        }
    }

    /// A device that the control service gave this address.
    pub fn known(&self, n: u8) -> Device {
        let device = self.device(new_secret());
        let address = address(&device.id, Ipv4Addr::new(10, 213, 1, n));
        device.book().registered(address).unwrap();
        device
    }
}

impl Device {
    pub fn book(&self) -> &Arc<Book> {
        self.daemon.book().unwrap()
    }

    pub fn ip(&self) -> Ipv4Addr {
        self.book().ip().unwrap()
    }

    /// Puts the key of a room on this device.
    pub fn owns(&self, key: &Secret) {
        let keys = KeyFiles(self.folder.path().into());
        keys.write(&name_of_room_key(&key.id()), key).unwrap();
    }

    pub fn accept(&self, documents: &[Envelope]) {
        for document in documents {
            self.book().accept(document, From::ControlService).unwrap();
        }
    }

    pub fn add(&self, room: &Id, documents: &[Envelope]) {
        self.book().update(|r| r.add_room(*room)).unwrap();
        self.accept(documents);
    }

    pub async fn ask(&self, request: Value) -> Result<Value, Failure> {
        self.daemon.handle(Request::parse(request)?, OURSELVES).await
    }

    pub async fn on(&self) {
        self.ask(json!({"do": "on"})).await.unwrap();
        until(10, "switched on", || {
            assert_eq!(self.state()["problem"], Value::Null);
            self.state()["power"] == "on"
        })
        .await;
    }

    pub fn state(&self) -> Value {
        serde_json::from_str(&self.daemon.states().borrow()).unwrap()
    }

    /// With whom packets can be exchanged now.
    pub fn sees(&self, other: &Device) -> bool {
        let stats = self.daemon.stats();
        let peers = stats["peers"].as_array().unwrap();
        peers.iter().any(|p| p["id"] == other.id.to_string())
    }

    pub fn dropped(&self, reason: &str) -> u64 {
        self.daemon.stats()["dropped"][reason].as_u64().unwrap_or(0)
    }

    pub fn host(&self, room: &Id, label: &str, ports: &[Port]) {
        let new = Hosting {
            room: *room,
            label: label.into(),
            ports: ports.to_vec(),
        };
        self.book().change_hosting(|all| all.push(new)).unwrap();
    }

    pub async fn send(&self, packet: &[u8]) {
        let sender = self.ends.lock().unwrap().as_ref().unwrap().0.clone();
        sender.send(packet.to_vec()).await.unwrap();
    }

    pub async fn next(&self, wait: Duration) -> Option<Vec<u8>> {
        let end = Instant::now() + wait;
        while Instant::now() < end {
            if let Ok(packet) = self.ends.lock().unwrap().as_mut().unwrap().1.try_recv() {
                return Some(packet);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        None
    }

    pub async fn gets(&self, packet: &[u8]) {
        let got = self.next(Duration::from_secs(5)).await;
        assert_eq!(got.as_deref(), Some(packet));
    }

    pub async fn gets_nothing(&self) {
        assert_eq!(self.next(Duration::from_millis(400)).await, None);
    }
}

/// What is needed to make documents without the control service.
pub struct Owner {
    pub key: Secret,
    pub room: Id,
    pub rooms: Rooms,
}

impl Owner {
    /// A room by this device, with these others in it.
    pub fn new(creator: &Device, alan: &Secret, name: &str, others: &[&Device]) -> Self {
        let key = new_secret();
        let keys = RootKeys {
            alan: alan.id(),
            address: address_key().id(),
        };
        let mut rooms = Rooms::new(keys, creator.id, creator.book().address().unwrap()).unwrap();
        let new: NewRoom = rooms.new_room(&key, name, "creator", unix_now()).unwrap();
        rooms.add_room(new.id).unwrap();
        for document in [&new.room, &new.rules, &new.members] {
            rooms.accept(document, unix_now()).unwrap();
        }
        let mut owner = Owner {
            key,
            room: new.id,
            rooms,
        };
        for (n, other) in others.iter().enumerate() {
            owner.join(other, &format!("friend {n}"));
        }
        let merged = owner
            .rooms
            .merge_joins(&owner.room, &owner.key, unix_now())
            .unwrap();
        merged.inspect(|list| owner.take(list));
        owner
    }

    /// The invite and the join that a device made with it.
    pub fn join(&mut self, device: &Device, name: &str) -> [Envelope; 2] {
        let invited = self
            .rooms
            .invite(&self.room, &self.key, new_secret(), "", 3600, unix_now());
        let (invite, code) = invited.unwrap();
        let join = code
            .join(
                device.book().device(),
                name,
                &device.book().address().unwrap(),
                false,
            )
            .unwrap();
        self.take(&invite);
        self.take(&join);
        [invite, join]
    }

    pub fn take(&mut self, document: &Envelope) {
        self.rooms.accept(document, unix_now()).unwrap();
    }

    pub fn documents(&self) -> Vec<Envelope> {
        self.rooms.room(&self.room).unwrap().documents()
    }

    pub fn give(&self, devices: &[&Device]) {
        for device in devices {
            device.add(&self.room, &self.documents());
        }
    }
}

/// Free for UDP and TCP, and given only once: a test may let go of its port and take it again. Below the ports that
/// systems hand out by themselves, and another part for each of the programs that test at the same time.
pub fn free_port() -> u16 {
    static NEXT: AtomicU16 = AtomicU16::new(1);
    // Whoever has the first port of a part has the part.
    static PART: LazyLock<(u16, TcpListener)> = LazyLock::new(|| {
        let mut parts = (20_000..32_000).step_by(100);
        let mine = parts.find_map(|first| Some((first, TcpListener::bind(("127.0.0.1", first)).ok()?)));
        mine.expect("ports for this program")
    });
    let first = PART.0;
    loop {
        let n = NEXT.fetch_add(1, Relaxed);
        assert!(n < 100, "no free port");
        // Not on all addresses: Windows' firewall would ask about it.
        let port = (Ipv4Addr::LOCALHOST, first + n);
        if UdpSocket::bind(port).is_ok() && TcpListener::bind(port).is_ok() {
            return first + n;
        }
    }
}

pub async fn until(seconds: u64, what: &str, condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(seconds), "timeout: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    eprintln!("{what} after {:?}", start.elapsed());
}

pub async fn connected(devices: &[&Device]) {
    let all = || {
        let pairs = devices.iter().flat_map(|a| devices.iter().map(move |b| (a, b)));
        pairs.filter(|(a, b)| a.id != b.id).all(|(a, b)| a.sees(b))
    };
    until(20, "all connected", all).await;
}

pub fn udp(from: (Ipv4Addr, u16), to: (Ipv4Addr, u16), payload: &[u8]) -> Vec<u8> {
    let builder = PacketBuilder::ipv4(from.0.octets(), to.0.octets(), 64).udp(from.1, to.1);
    let mut packet = Vec::new();
    builder.write(&mut packet, payload).unwrap();
    packet
}

/// A program that is no Alan, with a key of its choice.
pub async fn dial(world: &World, key: &Secret, to: &Device) -> (Endpoint, Connection) {
    dial_from(world, key, to, "127.0.0.1:0", 100).await
}

/// `streams`: how many the other end may open.
pub async fn dial_from(
    world: &World,
    key: &Secret,
    to: &Device,
    from: &str,
    streams: u32,
) -> (Endpoint, Connection) {
    let transport = QuicTransportConfig::builder()
        .max_concurrent_uni_streams(VarInt::from_u32(streams))
        .keep_alive_interval(Duration::from_secs(2))
        .build();
    let endpoint = Endpoint::builder(presets::Minimal)
        .relay_mode(iroh::RelayMode::Disabled)
        .clear_ip_transports()
        .bind_addr(from)
        .unwrap()
        .transport_config(transport)
        .address_lookup(world.lookup.clone())
        .secret_key(endpoint_key(key))
        .bind()
        .await
        .unwrap();
    let address = EndpointAddr::new(endpoint_id(&to.id).unwrap()).with_ip_addr(to.address);
    let connection = endpoint.connect(address, ALPN).await.unwrap();
    (endpoint, connection)
}

pub fn frame(json: &Value) -> Vec<u8> {
    let json = json.to_string();
    [&(json.len() as u32).to_be_bytes()[..], json.as_bytes()].concat()
}
