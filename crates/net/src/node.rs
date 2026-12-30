//! Connections to other devices: documents by a stream, packets by datagrams.
//!
//! A device that is not permitted may stay for a few seconds as a visitor and show documents, because it may know a
//! newer member list than we do, or a join. Until one of them permits it, it learns nothing and reaches nothing.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    net::Ipv4Addr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use alan_core::{
    Id,
    documents::{FORMAT, MAX_LABEL},
    envelope::{Envelope, MAX_ENVELOPE},
    filter::{Drop, Target, is_fragment},
    text,
};
use anyhow::{Context, Result, bail, ensure};
use data_encoding::BASE64;
use iroh::{
    Endpoint, EndpointAddr, RelayUrl, TransportAddr,
    endpoint::{
        ApplicationClose, Builder, Connection, ConnectionError, IncomingAddr, QuicTransportConfig,
        RecvStream, SendDatagramError, SendStream, VarInt,
    },
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use tokio::{
    sync::{mpsc, watch},
    task::JoinSet,
    time::{sleep, sleep_until, timeout},
};
use tracing::{debug, info, subscriber::NoSubscriber, warn};

use crate::{
    book::{Book, From, Hosting, room_of},
    https::{Certifier, MAX_NAMES, RENEW, Site},
    limits::{Handshakes, Places, Slot, Source},
    names::NameServer,
    relay::Home,
    util::{endpoint_id, endpoint_key, id_of, lock},
};

pub const ALPN: &[u8] = b"alan/3";

const TICK: Duration = Duration::from_millis(500);
const HANDSHAKE: Duration = Duration::from_secs(20);
/// How long the device with the higher id waits for the other one to dial.
const TURN: Duration = Duration::from_secs(2);
const MAX_BACKOFF: Duration = Duration::from_secs(10);
/// For those of whom the front desk says that they are offline.
const MAX_BACKOFF_OFFLINE: Duration = Duration::from_secs(60);
/// Two devices that dial each other at the same moment keep one connection.
const SAME_MOMENT: Duration = Duration::from_secs(10);
const DATAGRAM_BUFFER: usize = 512 * 1024;
const WRITE_TIMEOUT: Duration = Duration::from_secs(20);

const VISIT: Duration = Duration::from_secs(5);
/// Enough for an honest visitor to show its join, also through a relay. After that its place may go to the next one.
const SURE_VISIT: Duration = Duration::from_secs(2);
const MAX_VISITORS: usize = 24;
const VISITORS_PER_SOURCE: usize = 6;
/// What a visitor, and in each `PERIOD` a member, may send as documents.
const VISITORS_BUDGET: (usize, usize) = (64, 600 * 1024);
const MEMBERS_BUDGET: (usize, usize) = (2000, 4 * 1024 * 1024);
const PERIOD: Duration = Duration::from_secs(10);
const MAX_FRAME: usize = MAX_ENVELOPE + 64;
const MAX_LISTED: usize = 64;
/// In one frame about hosted games; `Filter` allows as many ports in all.
const MAX_HOSTED_PORTS: usize = alan_core::filter::MAX_HOSTED;

/// A relayed connection is moved to a better relay after this time, in which it may still become direct.
const SETTLE: Duration = Duration::from_secs(5);
/// Between two moves of the same connection; doubles each time.
const MOVE_AGAIN: Duration = Duration::from_secs(60);
const MAX_MOVE_AGAIN: Duration = Duration::from_secs(15 * 60);
/// iroh forgets the old relay only when the old connection has ended.
const FORGET: Duration = Duration::from_millis(100);
/// For the way through the new relay. After that, any will do.
const MOVE: Duration = Duration::from_secs(4);
const MAX_URL: usize = 300;
/// Of a public key.
const MAX_KEY: usize = 200;
/// After a certificate that could not be made.
const CERTIFY_AGAIN: Duration = Duration::from_secs(60);

const OFF: VarInt = VarInt::from_u32(0);
const REPLACED: VarInt = VarInt::from_u32(1);
/// The sender dials again at once, through the relay that the receiver has named.
const MOVED: VarInt = VarInt::from_u32(2);
const BAD_FRAME: VarInt = VarInt::from_u32(400);
const NOT_PERMITTED: VarInt = VarInt::from_u32(403);
const OTHER_PROTOCOL: VarInt = VarInt::from_u32(426);

/// In frames of a length (4 bytes, the highest first) and JSON.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Frame {
    /// First, and again when the rooms change: those through which the sender permits the receiver.
    Hello {
        format: u64,
        rooms: Vec<Id>,
    },
    Doc(Envelope),
    /// What the sender hosts in these rooms. Only for display.
    Hosted(Vec<Hosting>),
    /// The relay at which the sender can be reached, if it is one that an owner of a shared room runs.
    Relay(Option<RelayUrl>),
    /// The public key of the sender's sites, for the receiver to certify. Never another one in the same connection.
    Site(Binary),
    /// What the sender's own authority says about that key: see `https`.
    Certificate(Vec<Binary>),
}

/// As base64 in JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Binary(Vec<u8>);

impl Serialize for Binary {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&BASE64.encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for Binary {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let text = String::deserialize(from)?;
        let bytes = BASE64.decode(text.as_bytes());
        bytes.map(Binary).map_err(serde::de::Error::custom)
    }
}

fn hello(rooms: &[Id]) -> Frame {
    Frame::Hello {
        format: FORMAT,
        rooms: rooms.to_vec(),
    }
}

struct Link {
    id: Id,
    connection: Connection,
    dialled: bool,
    since: Instant,
    adopted: AtomicBool,
    /// Both sides permit each other: packets may flow.
    ready: AtomicBool,
    /// From the other side's last hello.
    their_rooms: Mutex<Vec<Id>>,
    hosted: Mutex<Vec<Hosting>>,
    their_relay: Mutex<Option<RelayUrl>>,
    their_site: watch::Sender<Option<Vec<u8>>>,
    sent: AtomicU64,
    received: AtomicU64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PeerStatus {
    pub id: Id,
    pub path: &'static str,
    pub rtt_ms: Option<u64>,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    #[serde(skip)]
    pub hosted: Vec<Hosting>,
}

#[derive(Clone)]
pub struct Node(Arc<Shared>);

struct Shared {
    book: Arc<Book>,
    ip: Ipv4Addr,
    endpoint: Endpoint,
    links: Mutex<HashMap<Id, Arc<Link>>>,
    /// The relay in use.
    home: watch::Receiver<Option<Home>>,
    /// Who dials again through our own relay, and since when.
    moving: Mutex<HashMap<Id, Instant>>,
    visitors: Arc<Places>,
    dropped: Mutex<BTreeMap<&'static str, u64>>,
    last_refusal: Mutex<Option<Instant>>,
    to_system: mpsc::Sender<Vec<u8>>,
    names: Mutex<NameServer>,
    newer_protocol: AtomicBool,
    https: Https,
}

/// What this device does for `https://`; each may be missing.
#[derive(Clone, Default)]
pub struct Https {
    /// For the sites of others.
    pub certifier: Option<Arc<dyn Certifier>>,
    /// The own ones.
    pub site: Option<Arc<Site>>,
}

impl Node {
    /// The endpoint gets this device's key and our transport settings; everything else is in `builder`.
    pub async fn bind(
        book: Arc<Book>,
        builder: Builder,
        to_system: mpsc::Sender<Vec<u8>>,
        home: watch::Receiver<Option<Home>>,
        https: Https,
    ) -> Result<Self> {
        let ip = book.ip();
        let transport = QuicTransportConfig::builder()
            .max_concurrent_bidi_streams(VarInt::from_u32(0))
            .max_concurrent_uni_streams(VarInt::from_u32(1))
            .stream_receive_window(VarInt::from_u32(512 * 1024))
            .receive_window(VarInt::from_u32(1024 * 1024))
            .datagram_receive_buffer_size(Some(DATAGRAM_BUFFER))
            .datagram_send_buffer_size(DATAGRAM_BUFFER)
            .max_idle_timeout(Some(Duration::from_secs(15).try_into()?))
            .build();
        let endpoint = builder
            .secret_key(endpoint_key(book.device()))
            .alpns(vec![ALPN.to_vec()])
            .transport_config(transport)
            .bind()
            .await?;
        let ports = endpoint.bound_sockets().iter().map(|a| a.port()).collect();
        book.filter(|f| f.tunnel_ports = ports);
        Ok(Node(Arc::new(Shared {
            book,
            ip,
            endpoint,
            links: Mutex::default(),
            home,
            moving: Mutex::default(),
            visitors: Places::new(MAX_VISITORS, VISITORS_PER_SOURCE, SURE_VISIT),
            dropped: Mutex::default(),
            last_refusal: Mutex::default(),
            to_system,
            names: Mutex::default(),
            newer_protocol: AtomicBool::new(false),
            https,
        })))
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.0.endpoint
    }

    /// Runs until the adapter or the endpoint fails. Dropping this leaves the connections open: see `close`.
    pub async fn run(&self, from_system: mpsc::Receiver<Vec<u8>>) -> Result<()> {
        tokio::select! {
            () = self.accept() => bail!("the connection to the network was closed"),
            () = self.send(from_system) => bail!("the network adapter was closed"),
            () = self.manage() => Ok(()),
        }
    }

    /// Tells the others, so that they need not wait for a timeout, and frees the socket. `run` must have been dropped,
    /// and this must be the last handle.
    ///
    /// Not with iroh's `close`: through a slow relay that waits for minutes, and once begun it cannot be cut short.
    pub async fn close(self, most: Duration) {
        let links = std::mem::take(&mut *lock(&self.0.links));
        let ends: Vec<_> = links
            .values()
            .map(|link| {
                link.connection.close(OFF, b"off");
                link.connection.weak_handle()
            })
            .collect();
        drop(links);
        let told = async {
            while ends.iter().any(|end| end.upgrade().is_some()) {
                sleep(Duration::from_millis(20)).await;
            }
        };
        let _ = timeout(most, told).await;
        // iroh calls this an error in the log.
        tracing::subscriber::with_default(NoSubscriber::new(), || drop(self));
    }

    /// The devices with which packets can be exchanged now.
    pub fn status(&self) -> Vec<PeerStatus> {
        let links = lock(&self.0.links);
        let ready = links.values().filter(|l| l.ready.load(Relaxed));
        ready
            .map(|l| {
                let (path, rtt) = path_of(&l.connection);
                PeerStatus {
                    id: l.id,
                    path,
                    rtt_ms: rtt.map(|d| d.as_micros().div_ceil(1000) as u64),
                    tx_bytes: l.sent.load(Relaxed),
                    rx_bytes: l.received.load(Relaxed),
                    hosted: lock(&l.hosted).clone(),
                }
            })
            .collect()
    }

    pub fn dropped(&self) -> BTreeMap<&'static str, u64> {
        lock(&self.0.dropped).clone()
    }

    /// Somebody runs a newer Alan that this one does not understand.
    pub fn met_newer_protocol(&self) -> bool {
        self.0.newer_protocol.load(Relaxed)
    }

    fn drop_packet(&self, reason: Drop) {
        *lock(&self.0.dropped).entry(reason.name()).or_default() += 1;
    }

    fn refuse(&self, connection: &Connection) {
        connection.close(NOT_PERMITTED, b"not permitted");
        self.drop_packet(Drop::RefusedConnection);
        let mut last = lock(&self.0.last_refusal);
        if last.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            *last = Some(Instant::now());
            info!("refused {:?}: not permitted", id_of(&connection.remote_id()));
        }
    }

    async fn accept(&self) {
        let handshakes = Handshakes::new();
        // Ends with this.
        let mut running = JoinSet::new();
        while let Some(incoming) = self.0.endpoint.accept().await {
            while running.try_join_next().is_some() {}
            // A stranger with a forged address gets a small stateless answer, and takes no slot.
            if matches!(incoming.remote_addr(), IncomingAddr::Ip(_)) && !incoming.remote_addr_validated() {
                let _ = incoming.retry();
                continue;
            }
            if self.on_the_old_way(&incoming.remote_addr()) {
                incoming.ignore();
                continue;
            }
            let source = Source::of(&incoming.remote_addr());
            let slot = source.and_then(|s| handshakes.start(s, Instant::now()));
            let Some((slot, place)) = slot else {
                incoming.ignore();
                self.drop_packet(Drop::RefusedConnection);
                continue;
            };
            let node = self.clone();
            running.spawn(async move {
                let handshake = async { incoming.accept().ok()?.await.ok() };
                let connection = tokio::select! {
                    connection = timeout(HANDSHAKE, handshake) => connection.ok().flatten(),
                    () = place.lost() => None,
                };
                drop(place);
                if let Some(connection) = connection {
                    node.attend(connection, false, Some(slot)).await;
                }
            });
        }
    }

    /// Stays with a connection until it ends.
    async fn attend(&self, connection: Connection, dialled: bool, slot: Option<Slot>) {
        let id = id_of(&connection.remote_id());
        let link = Arc::new(Link {
            id,
            connection,
            dialled,
            since: Instant::now(),
            adopted: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            their_rooms: Mutex::default(),
            hosted: Mutex::default(),
            their_relay: Mutex::default(),
            their_site: watch::Sender::new(None),
            sent: AtomicU64::new(0),
            received: AtomicU64::new(0),
        });
        let mut visit = None;
        if !self.0.book.permits(&id) {
            let place = slot.and_then(|slot| {
                let place = self.0.visitors.enter(slot.source, Instant::now())?;
                Some((slot, place))
            });
            if place.is_none() {
                return self.refuse(&link.connection);
            }
            visit = place;
        } else {
            // Not held while connected: many friends may share one address.
            if let Some(slot) = slot {
                slot.of_member();
            }
            if !self.adopt(&link) {
                return;
            }
        }

        let mut running = JoinSet::new();
        let (node, of_reader) = (self.clone(), link.clone());
        running.spawn(async move {
            if let Err(e) = node.read_frames(&of_reader).await {
                info!("documents from {:?}: {e:#}", of_reader.id);
                of_reader.connection.close(BAD_FRAME, b"bad frame");
            }
        });
        let (node, of_packets) = (self.clone(), link.clone());
        running.spawn(async move {
            while let Ok(packet) = of_packets.connection.read_datagram().await {
                node.receive(&of_packets, &packet);
            }
        });
        let served = async {
            let mut stream = None;
            if let Some((slot, place)) = visit {
                let permitted = tokio::select! {
                    result = timeout(VISIT, self.visit(&link)) => result.ok().and_then(Result::ok),
                    () = place.lost() => None,
                };
                drop(place);
                if permitted.is_none() {
                    if link.connection.close_reason().is_none() {
                        self.refuse(&link.connection);
                    }
                    return Ok(());
                }
                stream = permitted;
                if !self.adopt(&link) {
                    return Ok(());
                }
                slot.of_member();
            }
            self.keep_up(&link, stream).await
        };
        if let Err(e) = served.await {
            debug!("documents for {id:?}: {e:#}");
        }
        link.ready.store(false, Relaxed);
        let moved = |c: &ApplicationClose| c.error_code == MOVED;
        if matches!(link.connection.close_reason(), Some(ConnectionError::ApplicationClosed(c)) if moved(&c))
        {
            lock(&self.0.moving).insert(id, Instant::now());
        }
        link.connection.close(REPLACED, b"");
        running.abort_all();

        let mut links = lock(&self.0.links);
        if links.get(&id).is_some_and(|l| Arc::ptr_eq(l, &link)) {
            links.remove(&id);
        }
        drop(links);
        if link.adopted.load(Relaxed) {
            let reason = link.connection.close_reason().map(|r| r.to_string());
            info!("disconnected from {id:?}: {}", reason.unwrap_or_default());
        }
    }

    /// Makes this the connection for its device. Checks the permission under the lock that `manage` takes to
    /// disconnect.
    fn adopt(&self, link: &Arc<Link>) -> bool {
        let mut links = lock(&self.0.links);
        if !self.0.book.permits(&link.id) {
            drop(links);
            self.refuse(&link.connection);
            return false;
        }
        if let Some(old) = links.get(&link.id) {
            // Both sides must keep the same one of two: the one that the lower id dialled.
            let by_lower = old.dialled == (self.0.book.me < old.id);
            let crossed = old.dialled != link.dialled && old.since.elapsed() < SAME_MOMENT;
            if crossed && by_lower && old.connection.close_reason().is_none() {
                link.connection.close(REPLACED, b"replaced");
                return false;
            }
            old.ready.store(false, Relaxed);
            old.connection.close(REPLACED, b"replaced");
        }
        links.insert(link.id, link.clone());
        link.adopted.store(true, Relaxed);
        drop(links);
        info!("connected to {:?}", link.id);
        self.update_ready(link);
        true
    }

    /// Whether that device moves to our own relay just now, and this came through another one. Its first packets
    /// take all ways that it knows, and the connection stays on the one that we answer.
    fn on_the_old_way(&self, from: &IncomingAddr) -> bool {
        let IncomingAddr::Relay { url, endpoint_id } = from else {
            return false;
        };
        let home = self.0.home.borrow().as_ref().map(|home| home.url.clone());
        self.is_moving(&id_of(endpoint_id)) && home.is_some_and(|home| home != *url)
    }

    fn is_moving(&self, id: &Id) -> bool {
        let mut moving = lock(&self.0.moving);
        moving.retain(|_, since| since.elapsed() < MOVE);
        moving.contains_key(id)
    }

    /// The relay at which this device can be reached, if it is one that an owner of a room shared with `id` runs.
    fn own_relay(&self, id: &Id) -> Option<RelayUrl> {
        let home = self.0.home.borrow().clone()?;
        let shared = home.own && self.0.book.own_relays(Some(id)).contains(&home.url);
        shared.then_some(home.url)
    }

    /// Where this relayed connection should go, if it is on us to move it. iroh cannot give it another relay, so it is
    /// made anew: only for an owner's relay, only by one side, and never while it is direct.
    fn better_relay(&self, link: &Link) -> Option<RelayUrl> {
        let used = relay_of(&link.connection)?;
        let theirs = lock(&link.their_relay).clone()?;
        // Without one of our own, we probably cannot reach theirs either.
        if !self.0.home.borrow().as_ref().is_some_and(|home| home.own)
            || !self.0.book.own_relays(Some(&link.id)).contains(&theirs)
        {
            return None;
        }
        let mine = self.own_relay(&link.id);
        let good = used == theirs || Some(&used) == mine.as_ref();
        let on_us = mine.is_none() || self.0.book.me < link.id;
        (!good && on_us).then_some(theirs)
    }

    fn update_ready(&self, link: &Link) {
        let mine = self.0.book.shared_rooms(&link.id);
        let both = lock(&link.their_rooms).iter().any(|r| mine.contains(r));
        link.ready.store(both && link.adopted.load(Relaxed), Relaxed);
    }

    /// Greets a visitor, and waits until its documents permit it. The caller sets the time for all of it, because a
    /// visitor need not let us open a stream, or take anything from it.
    async fn visit(&self, link: &Link) -> Result<SendStream> {
        let mut changed = self.0.book.subscribe();
        let mut stream = link.connection.open_uni().await?;
        write(&mut stream, &hello(&[])).await?;
        loop {
            changed.borrow_and_update();
            if self.0.book.permits(&link.id) {
                return Ok(stream);
            }
            tokio::select! {
                result = changed.changed() => result?,
                _ = link.connection.closed() => bail!("it left"),
            }
        }
    }

    /// Sends our side of the stream to a member, now and after each change. `visited`: it was greeted as a visitor.
    async fn keep_up(&self, link: &Link, visited: Option<SendStream>) -> Result<()> {
        let book = &self.0.book;
        let mut changed = book.subscribe();
        let mut last_rooms = visited.is_some().then(Vec::new);
        let mut stream = match visited {
            Some(stream) => stream,
            None => timeout(WRITE_TIMEOUT, link.connection.open_uni()).await??,
        };
        let mut last_hosted = Vec::new();
        let mut home = self.0.home.clone();
        let mut last_relay = None;
        let mut their_site = link.their_site.subscribe();
        let mut site = self.0.https.site.as_ref().map(|s| s.public_key());
        // The names in the last certificate, and when the next one is due.
        let mut certified = Vec::new();
        let mut renew = Instant::now();
        let mut sent = HashSet::new();
        loop {
            changed.borrow_and_update();
            home.borrow_and_update();
            self.update_ready(link);

            let rooms = book.shared_rooms(&link.id);
            if last_rooms.as_ref() != Some(&rooms) {
                write(&mut stream, &hello(&rooms)).await?;
                last_rooms = Some(rooms.clone());
            }
            let documents = book.documents(&rooms);
            let current: HashSet<String> = documents.iter().map(|d| d.sig.clone()).collect();
            sent.retain(|sig| current.contains(sig));
            for document in documents {
                if sent.contains(&document.sig) {
                    continue;
                }
                // Whoever was removed a moment ago gets nothing more.
                ensure!(book.permits(&link.id), "no longer permitted");
                sent.insert(document.sig.clone());
                write(&mut stream, &Frame::Doc(document)).await?;
            }
            let mut hosted = book.hosting();
            hosted.retain(|h| rooms.contains(&h.room));
            if hosted != last_hosted {
                write(&mut stream, &Frame::Hosted(hosted.clone())).await?;
                last_hosted = hosted;
            }
            let relay = self.own_relay(&link.id);
            if relay != last_relay {
                write(&mut stream, &Frame::Relay(relay.clone())).await?;
                last_relay = relay;
            }
            if let Some(key) = site.take() {
                write(&mut stream, &Frame::Site(Binary(key))).await?;
            }
            let key = their_site.borrow_and_update().clone();
            if let (Some(certifier), Some(key)) = (&self.0.https.certifier, key) {
                let mut names = book.names_of(&link.id);
                names.retain(|name| alan_pki::names::check(name).is_ok());
                names.truncate(MAX_NAMES);
                if !names.is_empty() && (names != certified || renew <= Instant::now()) {
                    match certifier.certify(&key, &names) {
                        Ok(chain) => {
                            let chain = chain.into_iter().map(Binary).collect();
                            write(&mut stream, &Frame::Certificate(chain)).await?;
                            renew = Instant::now() + RENEW;
                        }
                        Err(e) => {
                            warn!("no certificate for {:?}: {e:#}", link.id);
                            renew = Instant::now() + CERTIFY_AGAIN;
                        }
                    }
                    certified = names;
                }
            }

            tokio::select! {
                result = changed.changed() => result?,
                result = home.changed() => result?,
                result = their_site.changed() => result?,
                () = sleep_until(renew.into()), if !certified.is_empty() => {}
                _ = link.connection.closed() => return Ok(()),
            }
        }
    }

    async fn read_frames(&self, link: &Link) -> Result<()> {
        let Ok(mut stream) = link.connection.accept_uni().await else {
            return Ok(());
        };
        let mut greeted = false;
        let mut start = Instant::now();
        let mut used = (0, 0);
        while let Some((frame, size)) = read(&mut stream).await? {
            used = (used.0 + 1, used.1 + size);
            if start.elapsed() > PERIOD {
                (start, used) = (Instant::now(), (1, size));
            }
            let over = |budget: (usize, usize)| used.0 > budget.0 || used.1 > budget.1;
            if !link.adopted.load(Relaxed) {
                ensure!(!over(VISITORS_BUDGET), "too much from a visitor");
            } else if over(MEMBERS_BUDGET) {
                // Not reading makes the other side wait.
                sleep(PERIOD.saturating_sub(start.elapsed())).await;
            }
            let Some(frame) = frame else { continue };
            match frame {
                Frame::Hello { format, rooms } => {
                    if format != FORMAT {
                        // A stranger can say anything.
                        let newer = format > FORMAT && link.adopted.load(Relaxed);
                        self.0.newer_protocol.fetch_or(newer, Relaxed);
                        link.connection.close(OTHER_PROTOCOL, b"other protocol");
                        return Ok(());
                    }
                    ensure!(rooms.len() <= MAX_LISTED, "too many rooms");
                    greeted = true;
                    *lock(&link.their_rooms) = rooms;
                    self.update_ready(link);
                }
                _ if !greeted => bail!("no hello"),
                Frame::Doc(document) => {
                    let room = room_of(&document);
                    let from = match link.adopted.load(Relaxed) {
                        true => From::Member,
                        false => From::Visitor,
                    };
                    self.0.book.take(&document, room.as_ref(), from);
                }
                Frame::Hosted(hosted) => {
                    let ports: usize = hosted.iter().map(|h| h.ports.len()).sum();
                    ensure!(
                        hosted.len() <= MAX_LISTED && ports <= MAX_HOSTED_PORTS,
                        "too many games"
                    );
                    ensure!(
                        hosted.iter().all(|h| is_label(&h.label)),
                        "a label is not readable"
                    );
                    *lock(&link.hosted) = hosted;
                }
                Frame::Relay(relay) => {
                    let length = relay.as_ref().map_or(0, |url| url.as_str().len());
                    ensure!(length <= MAX_URL, "a relay's address is too long");
                    *lock(&link.their_relay) = relay;
                }
                Frame::Site(key) => {
                    ensure!(key.0.len() <= MAX_KEY, "a key is too long");
                    let known = link.their_site.borrow().clone();
                    ensure!(known.is_none_or(|known| known == key.0), "another key");
                    link.their_site.send_replace(Some(key.0));
                }
                Frame::Certificate(chain) => {
                    // Only from members, and only if we have asked for it.
                    if let (true, Some(site)) = (link.adopted.load(Relaxed), &self.0.https.site) {
                        let chain = chain.into_iter().map(|cert| cert.0).collect();
                        site.take(link.id, chain, &self.0.book)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn receive(&self, link: &Link, packet: &[u8]) {
        if !link.ready.load(Relaxed) {
            return self.drop_packet(Drop::NotAMember);
        }
        let now = Instant::now();
        let mut packet = packet.to_vec();
        let released = self.0.book.filter(|filter| {
            filter.enter(&link.id, &mut packet, now)?;
            Ok(match is_fragment(&packet) {
                true => filter.released(&link.id, now),
                false => Vec::new(),
            })
        });
        match released {
            Err(reason) => self.drop_packet(reason),
            Ok(released) => {
                link.received.fetch_add(packet.len() as u64, Relaxed);
                self.to_system(packet);
                released.into_iter().for_each(|p| self.to_system(p));
            }
        }
    }

    fn to_system(&self, packet: Vec<u8>) {
        if self.0.to_system.try_send(packet).is_err() {
            self.drop_packet(Drop::QueueFull);
        }
    }

    /// Never waits for a connection, so that one slow member cannot hold up the others.
    async fn send(&self, mut from_system: mpsc::Receiver<Vec<u8>>) {
        while let Some(mut packet) = from_system.recv().await {
            let now = Instant::now();
            let targets = match self.0.book.filter(|f| f.leave(&mut packet, now)) {
                Ok(Target::Peer(id)) => vec![id],
                Ok(Target::Peers(ids)) => ids,
                Ok(Target::NameServer) => {
                    let names = self.0.book.names();
                    let answers = lock(&self.0.names).answer(&packet, self.0.ip, &names, now);
                    answers.into_iter().for_each(|a| self.to_system(a));
                    continue;
                }
                Err(reason) => {
                    self.drop_packet(reason);
                    continue;
                }
            };
            let links: Vec<_> = {
                let all = lock(&self.0.links);
                let known = targets.iter().filter_map(|id| all.get(id));
                known.filter(|l| l.ready.load(Relaxed)).cloned().collect()
            };
            if links.is_empty() {
                self.drop_packet(Drop::NotConnected);
            }
            let packet = bytes::Bytes::from(packet);
            for link in links {
                match link.connection.send_datagram(packet.clone()) {
                    Ok(()) => {
                        link.sent.fetch_add(packet.len() as u64, Relaxed);
                    }
                    Err(SendDatagramError::TooLarge) => self.drop_packet(Drop::TooLarge),
                    Err(_) => self.drop_packet(Drop::NotConnected),
                }
            }
        }
    }

    /// Disconnects whoever is no longer permitted, and dials the others.
    async fn manage(&self) {
        struct Dial {
            next: Instant,
            backoff: Duration,
            running: bool,
            /// Since when the connection should be on another relay.
            misplaced: Option<Instant>,
            next_move: Instant,
            move_again: Duration,
        }
        let book = &self.0.book;
        let mut dials: HashMap<Id, Dial> = HashMap::new();
        let mut running: JoinSet<(Id, Option<Connection>)> = JoinSet::new();
        let mut dialled = None;
        // Ends with this.
        let mut attending = JoinSet::new();
        let mut changed = book.subscribe();
        loop {
            changed.borrow_and_update();
            let unwanted: Vec<_> = {
                let mut links = lock(&self.0.links);
                let ids: Vec<Id> = links.keys().filter(|id| !book.permits(id)).copied().collect();
                ids.iter().filter_map(|id| links.remove(id)).collect()
            };
            for link in unwanted {
                link.ready.store(false, Relaxed);
                self.refuse(&link.connection);
            }

            while let Some(done) = dialled.take().or_else(|| running.try_join_next()) {
                let Ok((id, connection)) = done else { continue };
                if let Some(dial) = dials.get_mut(&id) {
                    let offline = book.is_online(&id) == Some(false);
                    let most = if offline { MAX_BACKOFF_OFFLINE } else { MAX_BACKOFF };
                    dial.running = false;
                    dial.next = Instant::now() + dial.backoff;
                    dial.backoff = (dial.backoff * 2).min(most);
                }
                if let Some(connection) = connection {
                    let node = self.clone();
                    attending.spawn(async move { node.attend(connection, true, None).await });
                }
            }
            while attending.try_join_next().is_some() {}
            let peers: HashSet<Id> = book.peers().into_iter().collect();
            dials.retain(|id, dial| dial.running || peers.contains(id));
            for id in peers {
                let first = if book.me < id { Duration::ZERO } else { TURN };
                let dial = dials.entry(id).or_insert_with(|| Dial {
                    next: Instant::now() + first,
                    backoff: TICK,
                    running: false,
                    misplaced: None,
                    next_move: Instant::now(),
                    move_again: MOVE_AGAIN,
                });
                let Some(address) = endpoint_id(&id) else { continue };
                let link = lock(&self.0.links).get(&id).cloned();
                if let Some(link) = link {
                    // When it ends, the lower id has the first turn again.
                    dial.next = dial.next.max(Instant::now() + first);
                    if link.since.elapsed() > MAX_BACKOFF {
                        dial.backoff = TICK; // it has lasted, so it was not refused
                    }
                    let Some(relay) = self.better_relay(&link) else {
                        dial.misplaced = None;
                        if dial.next_move.elapsed() > dial.move_again {
                            dial.move_again = MOVE_AGAIN;
                        }
                        continue;
                    };
                    let misplaced = dial.misplaced.get_or_insert_with(Instant::now).elapsed();
                    if dial.running || misplaced < SETTLE || dial.next_move > Instant::now() {
                        continue;
                    }
                    info!(
                        "moving to the relay {} with {id:?}",
                        relay.host_str().unwrap_or_default()
                    );
                    dial.misplaced = None;
                    dial.next_move = Instant::now() + dial.move_again;
                    dial.move_again = (dial.move_again * 2).min(MAX_MOVE_AGAIN);
                    dial.running = true;
                    link.ready.store(false, Relaxed);
                    link.connection.close(MOVED, b"moved");
                    lock(&self.0.links).retain(|_, l| !Arc::ptr_eq(l, &link));
                    drop(link);
                    let endpoint = self.0.endpoint.clone();
                    running.spawn(async move {
                        sleep(FORGET).await;
                        let address = EndpointAddr::new(address).with_relay_url(relay);
                        let attempt = timeout(MOVE, endpoint.connect(address, ALPN));
                        (id, attempt.await.ok().and_then(Result::ok))
                    });
                    continue;
                }
                if dial.running || dial.next > Instant::now() || self.is_moving(&id) {
                    continue;
                }
                dial.running = true;
                let endpoint = self.0.endpoint.clone();
                // iroh also asks its public directory, but these may be faster, or all there is.
                let relays = book.relays_to(&id).into_iter().map(TransportAddr::Relay);
                let address = EndpointAddr::from_parts(address, relays);
                running.spawn(async move {
                    let attempt = endpoint.connect(address, ALPN);
                    (id, timeout(HANDSHAKE, attempt).await.ok().and_then(Result::ok))
                });
            }
            tokio::select! {
                _ = timeout(TICK, changed.changed()) => {}
                Some(done) = running.join_next() => dialled = Some(done),
            }
        }
    }
}

/// The path that iroh has selected for sending, or the fastest one without a selection.
fn path_of(connection: &Connection) -> (&'static str, Option<Duration>) {
    let paths = connection.paths();
    let path = paths.iter().find(|p| p.is_selected());
    let Some(path) = path.or_else(|| paths.iter().min_by_key(|p| p.rtt())) else {
        return ("none", None);
    };
    let kind = if path.is_relay() { "relayed" } else { "direct" };
    (kind, Some(path.rtt()))
}

/// The relay that carries this connection now; `None` for a direct one.
fn relay_of(connection: &Connection) -> Option<RelayUrl> {
    let paths = connection.paths();
    let path = paths.iter().find(|p| p.is_selected())?;
    match path.remote_addr() {
        TransportAddr::Relay(url) => Some(url.clone()),
        _ => None,
    }
}

pub fn is_label(label: &str) -> bool {
    label.is_empty() || text::check_visible(label, MAX_LABEL).is_ok()
}

async fn write(stream: &mut SendStream, frame: &Frame) -> Result<()> {
    let json = serde_json::to_vec(frame)?;
    let all = [&(json.len() as u32).to_be_bytes()[..], &json].concat();
    Ok(timeout(WRITE_TIMEOUT, stream.write_all(&all)).await??)
}

/// `None` for a kind that a later Alan has added.
fn parse(json: &[u8]) -> Result<Option<Frame>> {
    let all: BTreeMap<String, Value> = serde_json::from_slice(json).context("not a frame")?;
    let mut all = all.into_iter();
    let (Some((kind, mut content)), None) = (all.next(), all.next()) else {
        bail!("not a frame");
    };
    if !["hello", "doc", "hosted", "relay", "site", "certificate"].contains(&kind.as_str()) {
        return Ok(None);
    }
    if kind == "hosted"
        && let Some(games) = content.as_array_mut()
    {
        // Such as one with a new kind of port.
        games.retain(|game| Hosting::deserialize(game).is_ok());
    }
    let frame = Value::Object([(kind, content)].into_iter().collect());
    Ok(Some(serde_json::from_value(frame).context("not a frame")?))
}

/// `None` when the connection has ended.
async fn read(stream: &mut RecvStream) -> Result<Option<(Option<Frame>, usize)>> {
    let mut length = [0; 4];
    if stream.read_exact(&mut length).await.is_err() {
        return Ok(None);
    }
    let length = u32::from_be_bytes(length) as usize;
    ensure!(length <= MAX_FRAME, "a frame is too long");
    // Grows with what arrives, not with what is announced.
    let mut json = Vec::new();
    let mut part = [0; 4096];
    while json.len() < length {
        let most = (length - json.len()).min(part.len());
        match stream.read(&mut part[..most]).await {
            Ok(Some(n)) => json.extend_from_slice(&part[..n]),
            _ => return Ok(None),
        }
    }
    Ok(Some((parse(&json)?, length)))
}
