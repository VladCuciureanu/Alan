//! The connection to a front desk, over which everything goes. What it says is never trusted: `Book` checks every
//! document again.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    fmt,
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use alan_core::{
    Id, Refused, Secret,
    code::InviteCode,
    desk::{Desk, check_address, check_hello, is_on_this_pc, is_public, pass_proof, setup_proof},
    documents::{FORMAT, check_relay},
    envelope::Envelope,
    request,
};
use anyhow::{Context, Result as Any};
use futures_util::{SinkExt, StreamExt};
use iroh::RelayUrl;
use reqwest::{
    Client, Response, StatusCode, Url,
    dns::{Addrs, Name, Resolve, Resolving},
    header,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::{interval, interval_at, sleep, timeout},
};
use tokio_websockets::{ClientBuilder, Limits, Message, WebSocketStream};
use tracing::{info, warn};

use crate::util::{lock, random, unix_now};

const PATH: &str = "/v1/live";
const TIMEOUT: Duration = Duration::from_secs(15);
/// An answer or a refusal over HTTP.
const MAX_ANSWER: usize = 2 * 1024 * 1024;
/// All rooms at once, which is also the most that Cloudflare sends.
const MAX_MESSAGE: usize = 32 * 1024 * 1024;
/// Costs nothing at Cloudflare, and keeps routers from closing the line.
const PING: Duration = Duration::from_secs(50);
/// Without a word for so long, not even an answer to a ping, the connection is dead.
const SILENCE: Duration = Duration::from_secs(150);
/// Tells the front desk that this device is still there.
const SIGN_OF_LIFE: Duration = Duration::from_secs(300);
/// A connection that nobody follows ends after this time without a request.
const UNUSED: Duration = Duration::from_secs(20);

/// A front desk takes 60 requests in this time. What the app does by itself stops at half of them, so that whatever
/// happens in the rooms, the user can still remove somebody.
const PERIOD: Duration = Duration::from_secs(62);
const MOST: usize = 55;
const BY_ITSELF: usize = 30;

pub const BUSY: &str = "it is busy";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeskError {
    /// Not reachable, or not able to answer now.
    Down(String),
    /// This device's clock is wrong.
    Clock,
    /// It has another key than the one that this device was told.
    Changed,
    /// It is newer than this Alan.
    Newer,
    /// Another document was stored in between; this is it.
    Conflict(Option<Box<Envelope>>),
    Refused {
        code: String,
        message: String,
    },
}

impl fmt::Display for DeskError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            DeskError::Down(why) => write!(f, "the front desk cannot be reached: {why}"),
            DeskError::Clock => f.write_str("the clock of this device is wrong"),
            DeskError::Changed => f.write_str("the front desk has another key than before"),
            DeskError::Newer => f.write_str("the front desk is newer than this Alan: please update Alan"),
            DeskError::Conflict(_) => f.write_str("somebody else changed the same thing"),
            DeskError::Refused { code, message } => write!(f, "{message} ({code})"),
        }
    }
}

impl std::error::Error for DeskError {}

impl From<Refused> for DeskError {
    fn from(e: Refused) -> Self {
        DeskError::Refused {
            code: e.code().into(),
            message: e.to_string(),
        }
    }
}

type Result<T> = std::result::Result<T, DeskError>;

fn lost(why: &str) -> DeskError {
    DeskError::Down(why.into())
}

/// With what a device asks to be let in that a front desk does not know.
#[derive(Clone, Copy)]
pub enum Shown<'a> {
    Nothing,
    /// Also the key of a room itself, as if it were an invite.
    Invite(&'a InviteCode),
    Pass(&'a Secret),
    Setup(&'a Secret),
    /// The proof that the vault makes.
    Owner(&'a str),
}

/// What a front desk allows this device.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Rights {
    /// To create rooms there.
    #[serde(default)]
    pub create: bool,
    /// All that its owner may.
    #[serde(default)]
    pub owner: bool,
    /// Whether an invite of this device is enough for somebody who is new there.
    #[serde(default = "yes")]
    pub invites_let_in: bool,
}

fn yes() -> bool {
    true
}

/// The first thing that a front desk says.
#[derive(Debug, Clone)]
pub struct Hello {
    pub desk: Id,
    /// For rooms that have none of their own.
    pub relay: Option<RelayUrl>,
    pub rights: Rights,
}

/// What a front desk says without being asked.
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum News {
    Doc {
        room: Id,
        doc: Envelope,
    },
    /// Who is connected, and at which relay: sealed for the room.
    Online {
        room: Id,
        at: BTreeMap<Id, Option<String>>,
    },
    Closed {
        room: Id,
    },
    Rights(Rights),
}

pub type Hear = dyn Fn(&Id, News) + Send + Sync;

/// How it stands between this device and a front desk.
#[derive(Debug, Clone, Default)]
pub struct Standing {
    /// `None` without a connection.
    pub hello: Option<Hello>,
    /// Why the last attempt failed, or the last connection ended.
    pub trouble: Option<DeskError>,
}

/// One front desk. Connects when something is to be asked, and ends the connection when nobody needs it.
pub struct Line {
    device: Secret,
    pub desk: Desk,
    client: Client,
    hear: Arc<Hear>,
    session: tokio::sync::Mutex<Option<mpsc::Sender<Call>>>,
    standing: Arc<watch::Sender<Standing>>,
    followers: Arc<AtomicUsize>,
    /// When the last requests were made.
    recent: Mutex<VecDeque<Instant>>,
    /// One change at a time: each builds on the one before.
    pub changing: tokio::sync::Mutex<()>,
}

struct Call {
    request: Value,
    answer: oneshot::Sender<Result<Value>>,
}

type Socket = WebSocketStream<reqwest::Upgraded>;

/// While this lives, the connection stays although nothing is asked.
pub struct Following(Arc<AtomicUsize>);

impl Drop for Following {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}

/// `on_this_pc`: whether a front desk on this PC counts, which is for tests only.
pub fn check(address: &str, on_this_pc: bool) -> std::result::Result<(), Refused> {
    match on_this_pc && is_on_this_pc(address) {
        true => Ok(()),
        false => check_address(address),
    }
}

impl Line {
    /// The address must have been checked.
    pub fn new(desk: Desk, device: Secret, hear: Arc<Hear>) -> Any<Self> {
        // An error only says that somebody has chosen one already.
        let _ = (*iroh_relay::tls::default_provider()).clone().install_default();
        let here = is_on_this_pc(&desk.address);
        let mut client = Client::builder()
            .http1_only()
            .no_proxy()
            .https_only(!here)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(TIMEOUT);
        if !here {
            client = client.dns_resolver(Arc::new(PublicOnly));
        }
        Ok(Line {
            device,
            desk,
            client: client.build().context("cannot use HTTPS")?,
            hear,
            session: Default::default(),
            standing: Arc::new(watch::Sender::new(Standing::default())),
            followers: Arc::default(),
            recent: Mutex::default(),
            changing: Default::default(),
        })
    }

    pub fn standing(&self) -> watch::Receiver<Standing> {
        self.standing.subscribe()
    }

    pub fn hello(&self) -> Option<Hello> {
        self.standing.borrow().hello.clone()
    }

    pub fn follow(&self) -> Following {
        self.followers.fetch_add(1, Relaxed);
        Following(self.followers.clone())
    }

    pub fn has_rights(&self, rights: &Rights) {
        has_rights(&self.standing, rights);
    }

    /// Waits until the connection has ended.
    pub async fn ended(&self) -> DeskError {
        let mut standing = self.standing();
        let end = standing.wait_for(|s| s.hello.is_none()).await;
        let trouble = end.ok().and_then(|s| s.trouble.clone());
        trouble.unwrap_or_else(|| lost("the connection ended"))
    }

    fn requests(&self) -> usize {
        let mut recent = lock(&self.recent);
        while recent.front().is_some_and(|t| t.elapsed() > PERIOD) {
            recent.pop_front();
        }
        recent.len()
    }

    /// Whether there are requests left for something that the user did not ask for.
    pub fn has_reserve(&self) -> bool {
        self.requests() < BY_ITSELF
    }

    /// Waits until a request that the user did not ask for is all right.
    pub async fn reserve(&self) {
        while !self.has_reserve() {
            sleep(Duration::from_secs(1)).await;
        }
    }

    /// Makes sure that there is a connection. Nothing needs to be shown over one that is open already, except by
    /// somebody who comes as the owner.
    pub async fn connect(&self, shown: Shown<'_>) -> Result<Hello> {
        self.connected(shown).await.map(|(_, hello)| hello)
    }

    /// Ends the connection, and waits for its end.
    async fn hang_up(&self, session: &mut Option<mpsc::Sender<Call>>) {
        if session.take().is_some_and(|s| !s.is_closed()) {
            let mut standing = self.standing();
            let _ = timeout(TIMEOUT, standing.wait_for(|s| s.hello.is_none())).await;
        }
    }

    pub async fn close(&self) {
        self.hang_up(&mut *self.session.lock().await).await;
    }

    async fn connected(&self, shown: Shown<'_>) -> Result<(mpsc::Sender<Call>, Hello)> {
        let mut session = self.session.lock().await;
        if matches!(shown, Shown::Setup(_) | Shown::Owner(_)) {
            self.hang_up(&mut session).await;
        }
        if let Some(open) = session.as_ref().filter(|s| !s.is_closed())
            && let Some(hello) = self.hello()
        {
            return Ok((open.clone(), hello));
        }
        let opened = timeout(TIMEOUT, self.open(shown)).await;
        let opened = opened.unwrap_or_else(|_| Err(lost("no answer")));
        let before = self.standing.borrow().trouble.clone();
        let (socket, hello) = match opened {
            Ok(opened) => opened,
            Err(e) => {
                if before.as_ref() != Some(&e) {
                    warn!("{}: {e}", self.desk.address);
                }
                self.stand(None, Some(e.clone()));
                return Err(e);
            }
        };
        if before.is_some() {
            info!("{} can be reached again", self.desk.address);
        }
        self.stand(Some(hello.clone()), None);
        let (calls, asked) = mpsc::channel(8);
        let talk = Talk {
            socket,
            desk: hello.desk,
            hear: self.hear.clone(),
            standing: self.standing.clone(),
            followers: self.followers.clone(),
            waiting: HashMap::new(),
        };
        tokio::spawn(talk.run(asked));
        *session = Some(calls.clone());
        Ok((calls, hello))
    }

    fn stand(&self, hello: Option<Hello>, trouble: Option<DeskError>) {
        self.standing.send_replace(Standing { hello, trouble });
    }

    /// Asks for something, and waits for the answer.
    pub async fn ask<T: DeserializeOwned>(&self, what: &str, fields: Value) -> Result<T> {
        while self.requests() >= MOST {
            sleep(Duration::from_secs(1)).await;
        }
        lock(&self.recent).push_back(Instant::now());
        let mut request = fields;
        request["do"] = what.into();
        let mut tries = 0;
        let answer = loop {
            let (calls, _) = self.connected(Shown::Nothing).await?;
            let (answer, answered) = oneshot::channel();
            let call = Call {
                request: request.clone(),
                answer,
            };
            tries += 1;
            // One that was about to end has not sent it.
            if calls.send(call).await.is_err() && tries < 3 {
                sleep(Duration::from_millis(50)).await;
                continue;
            }
            break timeout(TIMEOUT, answered).await;
        };
        let answer = match answer {
            Ok(Ok(answer)) => answer?,
            Ok(Err(_)) => return Err(lost("the connection ended")),
            Err(_) => {
                // The next one gets a new connection.
                *self.session.lock().await = None;
                return Err(lost("no answer"));
            }
        };
        serde_json::from_value(answer).map_err(|_| lost("the answer makes no sense"))
    }

    async fn open(&self, shown: Shown<'_>) -> Result<(Socket, Hello)> {
        let url: Url = format!("{}{PATH}", self.desk.address)
            .parse()
            .map_err(|_| Refused::BadDesk)?;
        // The front desk compares it with the address that it was asked at.
        let host = url.host_str().ok_or(Refused::BadDesk)?;
        let host = url.port().map_or(host.into(), |port| format!("{host}:{port}"));
        let nonce = random();
        let mut request = self.client.get(url).header("Alan-Format", FORMAT);
        for (name, value) in request::sign(&self.device, "GET", &host, PATH, unix_now(), &nonce, b"") {
            request = request.header(name, value);
        }
        let (desk, me) = (&self.desk.id, self.device.id());
        let header = match shown {
            Shown::Nothing => None,
            Shown::Invite(code) => {
                let proof = request::registration_proof(&code.key, &me);
                Some(("Alan-Invite", format!("{}.{}.{proof}", code.room, code.key.id())))
            }
            Shown::Pass(key) => {
                let proof = pass_proof(key, desk, &me);
                Some(("Alan-Pass", format!("{}.{proof}", key.id())))
            }
            Shown::Setup(key) => Some(("Alan-Owner", format!("setup.{}", setup_proof(key, desk, &me)))),
            Shown::Owner(proof) => Some(("Alan-Owner", format!("owner.{proof}"))),
        };
        if let Some((name, value)) = header {
            request = request.header(name, value);
        }
        let key = data_encoding::BASE64.encode(&random::<16>());
        let request = request
            .header(header::CONNECTION, "Upgrade")
            .header(header::UPGRADE, "websocket")
            .header(header::SEC_WEBSOCKET_VERSION, "13")
            .header(header::SEC_WEBSOCKET_KEY, key);
        let response = request.send().await.map_err(down)?;
        let status = response.status();
        if status != StatusCode::SWITCHING_PROTOCOLS {
            return Err(refusal(status, &read(response).await?));
        }
        let stream = response.upgrade().await.map_err(down)?;
        let limits = Limits::default().max_payload_len(Some(MAX_MESSAGE));
        let mut socket = ClientBuilder::new().limits(limits).take_over(stream);
        let first = socket.next().await;
        let first = first
            .and_then(|m| m.ok())
            .ok_or_else(|| lost("it said nothing"))?;
        let on_this_pc = is_on_this_pc(&self.desk.address);
        let hello = introduced(first.as_text(), desk, &me, &nonce, on_this_pc)?;
        Ok((socket, hello))
    }
}

/// Checks who has answered.
fn introduced(
    text: Option<&str>,
    known: &Id,
    device: &Id,
    nonce: &[u8; 16],
    on_this_pc: bool,
) -> Result<Hello> {
    #[derive(Deserialize)]
    struct First {
        kind: String,
        format: u64,
    }
    #[derive(Deserialize)]
    struct Said {
        desk: Id,
        sig: String,
        relay: Option<String>,
        #[serde(flatten)]
        rights: Rights,
    }
    let text = text.unwrap_or_default();
    let first = serde_json::from_str(text).ok();
    let first = first
        .filter(|f: &First| f.kind == "hello")
        .ok_or_else(older_desk)?;
    if first.format != FORMAT {
        return Err(if first.format > FORMAT {
            DeskError::Newer
        } else {
            older_desk()
        });
    }
    let said: Said = serde_json::from_str(text).map_err(|_| lost("the answer makes no sense"))?;
    if said.desk != *known || check_hello(known, device, nonce, &said.sig).is_err() {
        return Err(DeskError::Changed);
    }
    // It must not lead into the user's network either.
    let good =
        |r: &String| check_relay(r).is_ok() && (on_this_pc || check_address(r.trim_end_matches('/')).is_ok());
    let relay = said.relay.filter(good).and_then(|r| r.parse().ok());
    Ok(Hello {
        desk: said.desk,
        relay,
        rights: said.rights,
    })
}

fn older_desk() -> DeskError {
    DeskError::Refused {
        code: "older_desk".into(),
        message: "the front desk is older than this Alan, and its owner has to update it".into(),
    }
}

/// An open connection, in a task of its own.
struct Talk {
    socket: Socket,
    desk: Id,
    hear: Arc<Hear>,
    standing: Arc<watch::Sender<Standing>>,
    followers: Arc<AtomicUsize>,
    waiting: HashMap<u64, oneshot::Sender<Result<Value>>>,
}

impl Talk {
    async fn run(mut self, mut calls: mpsc::Receiver<Call>) {
        let end = self.talk(&mut calls).await;
        calls.close();
        // Before anybody hears that it failed, so that nobody takes this one for open.
        self.standing.send_replace(Standing {
            hello: None,
            trouble: end.clone().err(),
        });
        let why = end.err().unwrap_or_else(|| lost("the connection ended"));
        for (_, waiting) in self.waiting.drain() {
            let _ = waiting.send(Err(why.clone()));
        }
        let _ = timeout(Duration::from_secs(1), self.socket.close()).await;
    }

    async fn talk(&mut self, calls: &mut mpsc::Receiver<Call>) -> Result<()> {
        let start = tokio::time::Instant::now();
        let mut ping = interval_at(start + PING, PING);
        let mut sign_of_life = interval_at(start + SIGN_OF_LIFE, SIGN_OF_LIFE);
        let mut look = interval(Duration::from_secs(2));
        let (mut last_heard, mut last_asked) = (Instant::now(), Instant::now());
        let mut number = 0;
        loop {
            tokio::select! {
                call = calls.recv() => {
                    let Some(Call { mut request, answer }) = call else {
                        return Ok(());
                    };
                    number += 1;
                    request["n"] = number.into();
                    // Those whose question was given up meanwhile.
                    self.waiting.retain(|_, waiting| !waiting.is_closed());
                    self.waiting.insert(number, answer);
                    last_asked = Instant::now();
                    self.say(Message::text(request.to_string())).await?;
                }
                message = self.socket.next() => {
                    let Some(Ok(message)) = message else {
                        return Err(lost("the connection ended"));
                    };
                    last_heard = Instant::now();
                    if let Some((code, _)) = message.as_close() {
                        return Err(match u16::from(code) {
                            4403 => refused("not_allowed".into(), "this device is blocked there".into()),
                            4409 => lost("another Alan has the same key"),
                            _ => lost("the connection ended"),
                        });
                    }
                    if let Some(text) = message.as_text().filter(|t| *t != "pong") {
                        self.heard(text);
                    }
                }
                _ = ping.tick() => self.say(Message::ping(&b"alan"[..])).await?,
                _ = sign_of_life.tick() => self.say(Message::text("ping")).await?,
                _ = look.tick() => {
                    if last_heard.elapsed() > SILENCE {
                        return Err(lost("it fell silent"));
                    }
                    if self.followers.load(Relaxed) == 0 && last_asked.elapsed() > UNUSED {
                        return Ok(());
                    }
                }
            }
        }
    }

    async fn say(&mut self, message: Message) -> Result<()> {
        let sent = timeout(TIMEOUT, self.socket.send(message)).await;
        sent.ok()
            .and_then(|s| s.ok())
            .ok_or_else(|| lost("the connection ended"))
    }

    fn heard(&mut self, text: &str) {
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return info!("a front desk said something that makes no sense");
        };
        if let Some(n) = value["n"].as_u64() {
            if let Some(waiting) = self.waiting.remove(&n) {
                let _ = waiting.send(answered(value));
            }
            return;
        }
        match serde_json::from_value(value) {
            Ok(News::Rights(rights)) => has_rights(&self.standing, &rights),
            Ok(news) => (self.hear)(&self.desk, news),
            // Something that a later one has added.
            Err(_) => {}
        }
    }
}

fn has_rights(standing: &watch::Sender<Standing>, rights: &Rights) {
    standing.send_modify(|s| s.hello.iter_mut().for_each(|h| h.rights = rights.clone()));
}

fn answered(answer: Value) -> Result<Value> {
    match answer["ok"].as_bool() {
        Some(true) => Ok(answer),
        _ => Err(failure(answer).unwrap_or_else(|| lost("the answer makes no sense"))),
    }
}

/// Looks up names, and leaves out what is not on the internet: an invite must not lead into the user's own network.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let public: Vec<SocketAddr> = found.filter(|a| is_public(a.ip())).collect();
            if public.is_empty() {
                return Err("its name leads to no address on the internet".into());
            }
            Ok(Box::new(public.into_iter()) as Addrs)
        })
    }
}

fn down(e: reqwest::Error) -> DeskError {
    // Without the address, and with the reason behind "error sending request".
    let e = e.without_url();
    let mut reason: &dyn std::error::Error = &e;
    while let Some(source) = reason.source() {
        reason = source;
    }
    DeskError::Down(reason.to_string())
}

async fn read(mut response: Response) -> Result<Vec<u8>> {
    let mut answer = Vec::new();
    while let Some(part) = response.chunk().await.map_err(down)? {
        answer.extend_from_slice(&part);
        if answer.len() > MAX_ANSWER {
            return Err(lost("the answer is too long"));
        }
    }
    Ok(answer)
}

/// Why there is no connection.
fn refusal(status: StatusCode, answer: &[u8]) -> DeskError {
    if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
        return lost(BUSY);
    }
    let answer = serde_json::from_slice(answer).ok().and_then(failure);
    match answer {
        Some(DeskError::Refused { code, .. }) if code == "limit" => lost(BUSY),
        Some(answer) => answer,
        None => DeskError::Down(format!("status {}", status.as_u16())),
    }
}

fn failure(answer: Value) -> Option<DeskError> {
    #[derive(Deserialize)]
    struct Answer {
        error: String,
        #[serde(default)]
        message: String,
        current: Option<Box<Envelope>>,
    }
    let a: Answer = serde_json::from_value(answer).ok()?;
    Some(match a.error.as_str() {
        "clock" => DeskError::Clock,
        "conflict" => DeskError::Conflict(a.current),
        // From its side.
        "older_format" => DeskError::Newer,
        "newer_format" => older_desk(),
        _ => refused(a.error, a.message),
    })
}

/// The text of another computer, for the user's eyes: short and without control characters.
fn refused(code: String, message: String) -> DeskError {
    let clean = |s: String| s.chars().filter(|c| !c.is_control()).take(200).collect();
    DeskError::Refused {
        code: clean(code),
        message: clean(message),
    }
}

#[cfg(test)]
mod tests {
    use alan_core::desk::hello;
    use serde_json::json;

    use super::*;
    use crate::util::new_secret;

    fn line() -> Line {
        let desk = Desk {
            id: new_secret().id(),
            address: "http://127.0.0.1:9".into(),
        };
        Line::new(desk, new_secret(), Arc::new(|_, _| {})).unwrap()
    }

    #[test]
    fn failures_are_told_apart() {
        let fail = |status, text: &str| refusal(StatusCode::from_u16(status).unwrap(), text.as_bytes());
        assert_eq!(fail(401, r#"{"error":"clock","message":""}"#), DeskError::Clock);
        for busy in [
            fail(503, r#"{"error":"limit"}"#),
            fail(429, "<html>"),
            fail(502, "<html>"),
        ] {
            assert_eq!(busy, lost(BUSY));
        }
        assert_eq!(fail(404, "<html>"), lost("status 404"));
        assert_eq!(fail(409, r#"{"error":"conflict"}"#), DeskError::Conflict(None));
        assert_eq!(fail(426, r#"{"error":"older_format"}"#), DeskError::Newer);
        assert_eq!(fail(426, r#"{"error":"newer_format"}"#), older_desk());
        let refused = fail(403, "{\"error\":\"not_allowed\",\"message\":\"no\\u001b\"}");
        assert!(
            matches!(refused, DeskError::Refused { code, message } if code == "not_allowed" && message == "no")
        );
    }

    #[test]
    fn some_requests_are_left_for_the_user() {
        let line = line();
        for _ in 0..BY_ITSELF {
            assert!(line.has_reserve());
            lock(&line.recent).push_back(Instant::now());
        }
        assert!(!line.has_reserve() && line.requests() < MOST);
    }

    #[test]
    fn only_addresses_on_the_internet_are_front_desks() {
        assert!(check("https://alan.example", false).is_ok());
        for near in [
            "http://127.0.0.1:8791",
            "https://127.0.0.1",
            "https://192.168.1.1",
            "https://router.local",
            "http://alan.example",
            "https://alan.example/sub",
        ] {
            assert_eq!(check(near, false), Err(Refused::BadDesk), "{near}");
        }
        assert!(check("http://127.0.0.1:8791", true).is_ok());
        assert!(check("http://192.168.1.1:80", true).is_err());
    }

    /// Whatever a name server says.
    #[tokio::test]
    async fn a_name_does_not_lead_to_this_pc() {
        let found = PublicOnly.resolve("localhost".parse().unwrap()).await;
        assert!(found.is_err());
    }

    #[test]
    fn a_front_desk_proves_its_key() {
        let (desk, device, nonce) = (new_secret(), new_secret().id(), [7; 16]);
        let say = |change: &dyn Fn(&mut Value)| {
            let sig = hello(&desk, &device, &nonce);
            let mut said =
                json!({"kind": "hello", "format": FORMAT, "desk": desk.id(), "sig": sig, "relay": null});
            change(&mut said);
            said.to_string()
        };
        let check = |text: &str, known: &Id| introduced(Some(text), known, &device, &nonce, false);
        let known = desk.id();
        let good = check(&say(&|_| {}), &known).unwrap();
        assert!(good.desk == known && !good.rights.create && !good.rights.owner);
        assert!(good.rights.invites_let_in);
        assert!(
            check(&say(&|s| s["news"] = 1.into()), &known).is_ok(),
            "later additions"
        );
        let nonsense = say(&|s| s["invites_let_in"] = "x".into());
        assert_eq!(
            check(&nonsense, &known).unwrap_err(),
            lost("the answer makes no sense")
        );

        let other = new_secret();
        assert_eq!(check(&say(&|_| {}), &other.id()).unwrap_err(), DeskError::Changed);
        // It names the right key without having it, or shows what it said to somebody else.
        let forged = say(&|s| s["sig"] = hello(&other, &device, &nonce).into());
        assert_eq!(check(&forged, &known).unwrap_err(), DeskError::Changed);
        let old = say(&|s| s["sig"] = hello(&desk, &device, &[8; 16]).into());
        assert_eq!(check(&old, &known).unwrap_err(), DeskError::Changed);

        assert_eq!(
            check(&say(&|s| s["format"] = 4.into()), &known).unwrap_err(),
            DeskError::Newer
        );
        assert_eq!(
            check(&say(&|s| s["format"] = 2.into()), &known).unwrap_err(),
            older_desk()
        );
        assert_eq!(check(r#"{"kind":"room"}"#, &known).unwrap_err(), older_desk());
        assert_eq!(
            introduced(None, &known, &device, &nonce, false).unwrap_err(),
            older_desk()
        );

        let relay = |url: &'static str| check(&say(&|s| s["relay"] = url.into()), &known).unwrap().relay;
        assert!(relay("https://relay.example").is_some());
        for near in [
            "http://127.0.0.1:3340",
            "https://192.168.1.1",
            "http://relay.example",
            "https://nas.lan",
            "x",
        ] {
            assert!(relay(near).is_none(), "{near}");
        }
    }
}
