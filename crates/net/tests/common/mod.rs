//! Whole daemons in one process, joined by iroh over loopback without relays. Channels stand in for the adapters.
#![allow(dead_code)]

use std::{
    collections::{BTreeSet, HashMap},
    net::{Ipv4Addr, TcpListener, UdpSocket},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU16, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use alan_core::{
    Id, NewRoom, Secret,
    addresses::home,
    desk::Desk,
    documents::{More, Site},
    envelope::Envelope,
    filter::Port,
    rooms::Rooms,
};
use alan_net::{
    adapter::{Adapter, QUEUE},
    book::{Book, From, Hosting, room_of},
    commands::{OURSELVES, Request},
    daemon::{Daemon, Failure, Options},
    firewall::Firewall,
    https::{self, AuthorityFiles},
    names::NoSystemNames,
    node::{ALPN, Https},
    store::{KeyFiles, KeyStore},
    util::{endpoint_id, endpoint_key, fill, new_secret, random, unix_now},
    vault::{LocalVault, name_of_owner_key, name_of_room_key},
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

/// The front desk of rooms that are made here, without anybody at its address.
pub fn nobody() -> Desk {
    Desk {
        id: Secret::from_bytes(&[9; 32]).id(),
        address: NOWHERE.into(),
    }
}

pub struct World {
    pub lookup: MemoryLookup,
    /// The address of the front desk.
    pub desk: String,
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
    pub site: Arc<https::Site>,
    pub daemon: Daemon,
    pub id: Id,
    pub folder: TempDir,
    pub address: std::net::SocketAddr,
    ends: Ends,
}

impl World {
    pub fn new(desk: &str) -> Self {
        World {
            lookup: MemoryLookup::new(),
            desk: desk.into(),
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
        let site = https::Site::new().unwrap();
        let (lookup, of_adapter) = (self.lookup.clone(), ends.clone());
        let keys = Arc::new(KeyFiles(folder.path().into()));
        let daemon = Daemon::new(Options {
            vault: Arc::new(LocalVault::open(folder.path(), keys).unwrap()),
            desk: Some(self.desk.clone()),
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
            https: Https {
                certifier: Some(Arc::new(AuthorityFiles::new(folder.path().into()))),
                site: Some(site.clone()),
            },
            persistent: false,
        })
        .unwrap();
        daemon.start();
        Device {
            firewall,
            site,
            daemon,
            id,
            folder,
            address,
            ends,
        }
    }

    /// A device that a front desk knows.
    pub fn known(&self) -> Device {
        self.known_as(new_secret())
    }

    pub fn known_as(&self, key: Secret) -> Device {
        let device = self.device(key);
        device.book().registered(&nobody()).unwrap();
        device
    }
}

impl Device {
    pub fn book(&self) -> &Arc<Book> {
        self.daemon.book().unwrap()
    }

    pub fn ip(&self) -> Ipv4Addr {
        self.book().ip()
    }

    /// Puts the key of a room on this device.
    pub fn owns(&self, key: &Secret) {
        let keys = KeyFiles(self.folder.path().into());
        keys.write(&name_of_room_key(&key.id()), key).unwrap();
    }

    /// Makes this device the owner of a front desk, without asking there.
    pub fn owns_desk(&self, desk: &Desk, key: &Secret) {
        let keys = KeyFiles(self.folder.path().into());
        keys.write(&name_of_owner_key(&desk.id), key).unwrap();
        self.book()
            .change_settings(|s| {
                s.owned.insert(desk.id);
            })
            .unwrap();
        self.book().registered(desk).unwrap();
    }

    pub fn accept(&self, documents: &[Envelope]) {
        for document in documents {
            let room = room_of(document).unwrap();
            let desk = self.book().with_room(&room, |_, r| r.desk().id).unwrap();
            self.book().accept(document, From::Desk(desk)).unwrap();
        }
    }

    pub fn add(&self, room: &Id, desk: &Desk, documents: &[Envelope]) {
        self.book().update(|r| r.add_room(*room, desk.clone())).unwrap();
        self.accept(documents);
    }

    pub async fn ask(&self, request: Value) -> Result<Value, Failure> {
        self.daemon.handle(Request::parse(request)?, OURSELVES).await
    }

    pub async fn on(&self) {
        self.ask(json!({"do": "on"})).await.unwrap();
        until(10, "switched on", || {
            // Many tests have a front desk that is not there. Linux says so at once, Windows after two seconds.
            let problem = &self.state()["problem"]["code"];
            assert!(*problem == Value::Null || problem == "desk_down", "{problem}");
            self.state()["power"] == "on"
        })
        .await;
    }

    /// Under which address another device is shown here.
    pub fn address_of(&self, other: &Device) -> Ipv4Addr {
        let state = self.state();
        let rooms = state["rooms"].as_array().unwrap();
        let mut members = rooms.iter().flat_map(|r| r["members"].as_array().unwrap());
        let shown = members.find(|m| m["id"] == other.id.to_string()).unwrap();
        shown["ip"].as_str().unwrap().parse().unwrap()
    }

    pub fn state(&self) -> Value {
        serde_json::from_str(&self.daemon.states().borrow()).unwrap()
    }

    /// The state as it is now, not as it was shown last.
    pub async fn now(&self) -> Value {
        let hello = self.ask(json!({"do": "hello", "protocol": 2})).await;
        hello.unwrap()["state"].clone()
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
            id: uuid::Builder::from_random_bytes(random()).into_uuid(),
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

/// What is needed to make documents without a front desk.
pub struct Owner {
    pub key: Secret,
    pub desk: Desk,
    pub room: Id,
    pub rooms: Rooms,
}

impl Owner {
    /// A room by this device, with these others in it.
    pub fn new(creator: &Device, name: &str, others: &[&Device]) -> Self {
        Self::at(nobody(), creator, name, others)
    }

    pub fn at(desk: Desk, creator: &Device, name: &str, others: &[&Device]) -> Self {
        let key = new_secret();
        let mut rooms = Rooms::new(creator.book().device());
        let new: NewRoom = rooms
            .new_room(&key, &desk, name, "creator", unix_now(), &mut fill)
            .unwrap();
        rooms.add_room(new.id, desk.clone()).unwrap();
        for document in [&new.room, &new.rules, &new.members] {
            rooms.accept(document, unix_now()).unwrap();
        }
        let mut owner = Owner {
            key,
            desk,
            room: new.id,
            rooms,
        };
        for (n, other) in others.iter().enumerate() {
            owner.join(other, &format!("friend {n}"));
        }
        let merged = owner
            .rooms
            .merge_joins(&owner.room, &owner.key, unix_now(), &mut fill)
            .unwrap();
        merged.inspect(|list| owner.take(list));
        owner
    }

    /// The invite and the join that a device made with it, which then can read the room.
    pub fn join(&mut self, device: &Device, name: &str) -> [Envelope; 2] {
        let invited = self.rooms.invite(
            &self.room,
            &self.key,
            new_secret(),
            "",
            3600,
            unix_now(),
            &mut fill,
        );
        let (invite, code) = invited.unwrap();
        let key = device.book().device();
        let (join, secret) = code.join(&invite, key, name, false, &mut fill).unwrap();
        let add = |r: &mut Rooms| {
            r.add_room(self.room, self.desk.clone())
                .and_then(|()| r.know_secret(secret))
        };
        device.book().update(add).unwrap();
        self.take(&invite);
        self.take(&join);
        [invite, join]
    }

    /// Gives a device a name in `.alan`.
    pub fn names(&mut self, device: &Device, name: &str) {
        let site = Site {
            id: uuid::Builder::from_random_bytes(random()).into_uuid(),
            name: name.into(),
            device: device.id,
            more: More::new(),
        };
        let named = self
            .rooms
            .set_site(&self.room, &self.key, site, unix_now(), &mut fill);
        self.take(&named.unwrap());
    }

    pub fn take(&mut self, document: &Envelope) {
        self.rooms.accept(document, unix_now()).unwrap();
    }

    pub fn documents(&self) -> Vec<Envelope> {
        self.rooms.room(&self.room).unwrap().documents()
    }

    pub fn give(&self, devices: &[&Device]) {
        for device in devices {
            device.add(&self.room, &self.desk, &self.documents());
        }
    }
}

/// Two keys that give the same address. Whoever wants the address of one certain device needs only longer.
pub fn twins() -> [Secret; 2] {
    let mut seen: HashMap<Ipv4Addr, Secret> = HashMap::new();
    loop {
        let new = new_secret();
        if let Some(old) = seen.insert(home(&new.id()), new.clone()) {
            return [old, new];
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

/// `flags`: s for SYN, a for ACK.
pub fn tcp(from: (Ipv4Addr, u16), to: (Ipv4Addr, u16), flags: &str, payload: &[u8]) -> Vec<u8> {
    let mut builder = PacketBuilder::ipv4(from.0.octets(), to.0.octets(), 64).tcp(from.1, to.1, 1, 1000);
    if flags.contains('s') {
        builder = builder.syn();
    }
    if flags.contains('a') {
        builder = builder.ack(1);
    }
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
