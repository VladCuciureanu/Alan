//! The control service's client. The service is never trusted: `Book` checks every document again.

use std::{
    collections::VecDeque,
    fmt,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use alan_core::{
    Id, Refused, Secret,
    addresses::Address,
    code::InviteCode,
    envelope::{Envelope, MAX_ENVELOPE},
    request,
};
use anyhow::{Context, Result as Any, ensure};
use reqwest::{Client, Method, Response, StatusCode, Url, header};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio_websockets::{ClientBuilder, Limits, WebSocketStream};

use crate::util::{lock, random, unix_now};

const TIMEOUT: Duration = Duration::from_secs(15);
/// A room with all its invites and joins.
const MAX_ANSWER: usize = 4 * 1024 * 1024;
/// The service allows each device 90 requests in this time. What the app does by itself stops at half of them, so that
/// whatever happens in the rooms, the user can still remove somebody.
const PERIOD: Duration = Duration::from_secs(185);
const BY_ITSELF: usize = 45;

#[derive(Debug, Clone)]
pub enum ControlError {
    /// Not reachable, or not able to answer now.
    Down(String),
    /// This device's clock is wrong.
    Clock,
    /// Another document was stored in between; this is it.
    Conflict(Option<Box<Envelope>>),
    Refused {
        code: String,
        message: String,
    },
}

impl fmt::Display for ControlError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            ControlError::Down(why) => write!(f, "the control service cannot be reached: {why}"),
            ControlError::Clock => f.write_str("the clock of this device is wrong"),
            ControlError::Conflict(_) => f.write_str("somebody else changed the same thing"),
            ControlError::Refused { code, message } => write!(f, "{message} ({code})"),
        }
    }
}

impl std::error::Error for ControlError {}

type Result<T> = std::result::Result<T, ControlError>;

#[derive(Debug, Deserialize)]
pub struct RoomView {
    pub room: Envelope,
    pub rules: Envelope,
    pub members: Envelope,
    pub invites: Vec<Envelope>,
    pub joins: Vec<Envelope>,
}

impl RoomView {
    /// In the order in which they can be accepted.
    pub fn documents(self) -> Vec<Envelope> {
        let mut all = vec![self.room, self.rules, self.members];
        all.extend(self.invites);
        all.extend(self.joins);
        all
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Live {
    Room { room: Id, doc: Envelope },
    Join { room: Id, doc: Envelope },
    Invite { room: Id, doc: Envelope },
    Online { room: Id, ids: Vec<Id> },
    Registry { doc: Envelope },
    Closed { room: Id },
}

pub type Socket = WebSocketStream<reqwest::Upgraded>;

#[derive(Clone)]
pub struct Control {
    device: Secret,
    url: Arc<Url>,
    client: Client,
    /// When the last requests were made.
    recent: Arc<Mutex<VecDeque<Instant>>>,
}

impl Control {
    pub fn new(url: &str, device: Secret) -> Any<Self> {
        let url: Url = url
            .parse()
            .context("the address of the control service is wrong")?;
        ensure!(
            matches!(url.scheme(), "https" | "http") && url.host_str().is_some() && url.path() == "/",
            "the address of the control service is wrong"
        );
        // An error only says that somebody has chosen one already.
        let _ = (*iroh_relay::tls::default_provider()).clone().install_default();
        let client = Client::builder()
            .http1_only()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(TIMEOUT)
            .build()
            .context("cannot use HTTPS")?;
        Ok(Control {
            device,
            url: Arc::new(url),
            client,
            recent: Arc::default(),
        })
    }

    /// For links.
    pub fn host(&self) -> String {
        let host = self.url.host_str().unwrap_or_default();
        match self.url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.into(),
        }
    }

    /// Whether there are requests left for something that the user did not ask for.
    pub fn has_reserve(&self) -> bool {
        let mut recent = lock(&self.recent);
        while recent.front().is_some_and(|t| t.elapsed() > PERIOD) {
            recent.pop_front();
        }
        recent.len() < BY_ITSELF
    }

    fn signed(&self, method: Method, path: &str, body: String) -> Result<reqwest::RequestBuilder> {
        let mut recent = lock(&self.recent);
        if recent.len() > BY_ITSELF {
            recent.pop_front();
        }
        recent.push_back(Instant::now());
        drop(recent);
        let url = self
            .url
            .join(path)
            .map_err(|e| ControlError::Down(e.to_string()))?;
        let headers = request::sign(
            &self.device,
            method.as_str(),
            path,
            unix_now(),
            &random(),
            body.as_bytes(),
        );
        let mut request = self.client.request(method, url);
        for (name, value) in headers {
            request = request.header(name, value);
        }
        if !body.is_empty() {
            request = request
                .header(header::CONTENT_TYPE, "application/json")
                .body(body);
        }
        Ok(request)
    }

    async fn send(&self, method: Method, path: &str, body: String) -> Result<Vec<u8>> {
        let request = self.signed(method, path, body)?.timeout(TIMEOUT);
        let response = request.send().await.map_err(down)?;
        let status = response.status();
        let answer = read(response).await?;
        if status.is_success() {
            return Ok(answer);
        }
        Err(failure(status, &answer))
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        parse(&self.send(Method::GET, path, String::new()).await?)
    }

    /// Finds this device's address, or gives it one if it holds an invite or is an admin of the service.
    pub async fn register(&self, invite: Option<&InviteCode>) -> Result<Address> {
        let mut body = json!({"version": env!("CARGO_PKG_VERSION")});
        if let Some(code) = invite {
            let proof = request::registration_proof(&code.key, &self.device.id());
            body["invite"] = json!({"room": code.room, "invite": code.key.id(), "proof": proof});
        }
        let answer = self.send(Method::POST, "/v1/device", body.to_string()).await?;
        parse(&answer)
    }

    /// `None` if there is none, or none for this device.
    pub async fn registry(&self) -> Result<Option<Envelope>> {
        match self.get("/v1/registry").await {
            Err(ControlError::Refused { code, .. }) if code == "not_found" => Ok(None),
            result => result.map(Some),
        }
    }

    pub async fn put_registry(&self, registry: &Envelope) -> Result<()> {
        self.send(Method::PUT, "/v1/registry", registry.to_json())
            .await
            .map(drop)
    }

    pub async fn create_room(&self, room: &Envelope, rules: &Envelope, members: &Envelope) -> Result<()> {
        let body = json!({"room": room, "rules": rules, "members": members}).to_string();
        self.send(Method::POST, "/v1/rooms", body).await.map(drop)
    }

    pub async fn room(&self, room: &Id) -> Result<RoomView> {
        self.get(&format!("/v1/rooms/{room}")).await
    }

    pub async fn delete_room(&self, room: &Id) -> Result<()> {
        let path = format!("/v1/rooms/{room}");
        self.send(Method::DELETE, &path, String::new()).await.map(drop)
    }

    /// Stores a new `room`, `rules`, `members` or `invite` document.
    pub async fn publish(&self, room: &Id, document: &Envelope) -> Result<()> {
        let (method, name) = match document.kind.as_str() {
            "invite" => (Method::POST, "invites"),
            kind => (Method::PUT, kind),
        };
        let path = format!("/v1/rooms/{room}/{name}");
        self.send(method, &path, document.to_json()).await.map(drop)
    }

    pub async fn delete_invite(&self, room: &Id, invite: &Id) -> Result<()> {
        let path = format!("/v1/rooms/{room}/invites/{invite}");
        self.send(Method::DELETE, &path, String::new()).await.map(drop)
    }

    pub async fn join(&self, join: &Envelope) -> Result<RoomView> {
        let body = json!({"join": join}).to_string();
        parse(&self.send(Method::POST, "/v1/join", body).await?)
    }

    pub async fn admin(&self, what: &str) -> Result<Value> {
        self.get(&format!("/v1/admin/{what}")).await
    }

    pub async fn live(&self) -> Result<Socket> {
        const PATH: &str = "/v1/live";
        let request = self
            .signed(Method::GET, PATH, String::new())?
            .header(header::CONNECTION, "Upgrade")
            .header(header::UPGRADE, "websocket")
            .header(header::SEC_WEBSOCKET_VERSION, "13")
            .header(
                header::SEC_WEBSOCKET_KEY,
                data_encoding::BASE64.encode(&random::<16>()),
            );
        let connect = async {
            let response = request.send().await.map_err(down)?;
            let status = response.status();
            if status != StatusCode::SWITCHING_PROTOCOLS {
                return Err(failure(status, &read(response).await?));
            }
            response.upgrade().await.map_err(down)
        };
        let stream = tokio::time::timeout(TIMEOUT, connect).await;
        let stream = stream.map_err(|_| ControlError::Down("no answer".into()))??;
        let limits = Limits::default().max_payload_len(Some(MAX_ENVELOPE + 1024));
        Ok(ClientBuilder::new().limits(limits).take_over(stream))
    }
}

fn down(e: reqwest::Error) -> ControlError {
    // Without the address, and with the reason behind "error sending request".
    let e = e.without_url();
    let mut reason: &dyn std::error::Error = &e;
    while let Some(source) = reason.source() {
        reason = source;
    }
    ControlError::Down(reason.to_string())
}

async fn read(mut response: Response) -> Result<Vec<u8>> {
    let mut answer = Vec::new();
    while let Some(part) = response.chunk().await.map_err(down)? {
        answer.extend_from_slice(&part);
        if answer.len() > MAX_ANSWER {
            return Err(ControlError::Down("the answer is too long".into()));
        }
    }
    Ok(answer)
}

fn parse<T: DeserializeOwned>(answer: &[u8]) -> Result<T> {
    serde_json::from_slice(answer).map_err(|_| ControlError::Down("the answer makes no sense".into()))
}

fn failure(status: StatusCode, answer: &[u8]) -> ControlError {
    #[derive(Deserialize)]
    struct Answer {
        error: String,
        #[serde(default)]
        message: String,
        current: Option<Box<Envelope>>,
    }
    let Ok(a) = serde_json::from_slice::<Answer>(answer) else {
        return ControlError::Down(format!("status {}", status.as_u16()));
    };
    // The text of another computer, for the user's eyes: short and without control characters.
    let clean = |s: String| {
        s.chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect::<String>()
    };
    match a.error.as_str() {
        "clock" => ControlError::Clock,
        "conflict" => ControlError::Conflict(a.current),
        "limit" => ControlError::Down("it is busy".into()),
        _ if status.is_server_error() => ControlError::Down(format!("status {}", status.as_u16())),
        _ => ControlError::Refused {
            code: clean(a.error),
            message: clean(a.message),
        },
    }
}

impl From<Refused> for ControlError {
    fn from(e: Refused) -> Self {
        ControlError::Refused {
            code: e.code().into(),
            message: e.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_are_told_apart() {
        let fail = |status, text: &str| failure(StatusCode::from_u16(status).unwrap(), text.as_bytes());
        assert!(matches!(
            fail(401, r#"{"error":"clock","message":""}"#),
            ControlError::Clock
        ));
        assert!(matches!(fail(503, r#"{"error":"limit"}"#), ControlError::Down(_)));
        assert!(matches!(fail(429, r#"{"error":"limit"}"#), ControlError::Down(_)));
        assert!(matches!(fail(502, "<html>"), ControlError::Down(_)));
        assert!(matches!(
            fail(409, r#"{"error":"conflict"}"#),
            ControlError::Conflict(None)
        ));
        let refused = fail(403, "{\"error\":\"not_allowed\",\"message\":\"no\\u001b\"}");
        assert!(
            matches!(refused, ControlError::Refused { code, message } if code == "not_allowed" && message == "no")
        );
    }

    #[test]
    fn some_requests_are_left_for_the_user() {
        let control = Control::new("http://127.0.0.1:9", crate::util::new_secret()).unwrap();
        for _ in 0..BY_ITSELF {
            assert!(control.has_reserve());
            let _ = control.signed(Method::GET, "/", String::new());
        }
        assert!(!control.has_reserve());
        for _ in 0..500 {
            let _ = control.signed(Method::GET, "/", String::new());
        }
        assert!(lock(&control.recent).len() <= BY_ITSELF + 1);
    }

    #[test]
    fn only_a_plain_address_is_a_service() {
        let new = |url: &str| Control::new(url, crate::util::new_secret());
        assert_eq!(new("https://alan.example").unwrap().host(), "alan.example");
        assert_eq!(new("http://localhost:8787").unwrap().host(), "localhost:8787");
        for bad in ["alan.example", "ftp://alan.example", "https://alan.example/sub"] {
            assert!(new(bad).is_err(), "{bad}");
        }
    }
}
