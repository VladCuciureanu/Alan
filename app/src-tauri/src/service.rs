//! One connection to the service: requests with their answers, and events for the window.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader, WriteHalf};
use tokio::sync::{Mutex as AsyncMutex, oneshot};
use tokio::task::AbortHandle;

use crate::pipe::Stream;
use crate::request::Request;

const PROTOCOL: u32 = 2;
const LONGEST_REQUEST: usize = 64 * 1024;
/// More than the contract's 64 KiB: the state of a few large rooms does not fit in that.
const LONGEST_MESSAGE: u64 = 1024 * 1024;
const PATIENCE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Failure {
    pub code: String,
    pub message: String,
}

impl Failure {
    pub fn new(code: &str, message: impl Into<String>) -> Failure {
        Failure {
            code: code.into(),
            message: message.into(),
        }
    }

    fn gone() -> Failure {
        Failure::new("service_gone", "the connection to the service has ended")
    }
}

/// What the window hears without asking.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Message {
    State {
        state: Value,
    },
    /// A code that came with a link.
    Link {
        text: String,
    },
    /// What a file holds that Alan was opened with.
    File {
        text: String,
    },
    BadFile,
    Gone,
    /// The user closes the window: the page hides it.
    Closing,
    /// The switch, pressed in the menu next to the clock.
    Press,
}

type Waiting = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, Failure>>>>>;

/// Dropping it closes the connection, and the service then switches off.
pub struct Service {
    write: AsyncMutex<WriteHalf<Box<dyn Stream>>>,
    waiting: Waiting,
    next: AtomicU64,
    reader: AbortHandle,
}

impl Drop for Service {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl Service {
    pub fn new(stream: Box<dyn Stream>, tell: impl Fn(Message) + Send + 'static) -> Service {
        let (read, write) = tokio::io::split(stream);
        let waiting = Waiting::default();
        let answers = waiting.clone();
        let reader = tokio::spawn(async move {
            let mut read = BufReader::new(read);
            while let Some(line) = next_line(&mut read).await {
                match serde_json::from_slice(&line) {
                    Ok(message) => receive(message, &answers, &tell),
                    Err(_) => break,
                }
            }
            answers.lock().unwrap().clear();
            tell(Message::Gone);
        });
        Service {
            write: write.into(),
            waiting,
            next: AtomicU64::new(1),
            reader: reader.abort_handle(),
        }
    }

    pub async fn hello(&self) -> Result<Value, Failure> {
        let hello = self.ask(&Request::Hello { protocol: PROTOCOL }).await?;
        let own = env!("CARGO_PKG_VERSION");
        match hello["version"].as_str() {
            Some(version) if version == own => Ok(hello),
            other => Err(Failure::new(
                "version_mismatch",
                format!("{own}, {}", other.unwrap_or("?")),
            )),
        }
    }

    pub async fn ask(&self, request: &Request) -> Result<Value, Failure> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut line = json!(request);
        line["id"] = id.into();
        let mut line = line.to_string();
        line.push('\n');
        if line.len() > LONGEST_REQUEST {
            return Err(Failure::new("bad_request", "too long"));
        }

        let (sender, answer) = oneshot::channel();
        self.waiting.lock().unwrap().insert(id, sender);
        if self.reader.is_finished() || self.write.lock().await.write_all(line.as_bytes()).await.is_err() {
            self.waiting.lock().unwrap().remove(&id);
            return Err(Failure::gone());
        }
        match tokio::time::timeout(PATIENCE, answer).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) => Err(Failure::gone()),
            Err(_) => {
                self.waiting.lock().unwrap().remove(&id);
                Err(Failure::new("timeout", "the service does not answer"))
            }
        }
    }
}

/// Nothing at the end of the connection, and for a line that is too long.
async fn next_line(read: &mut (impl AsyncRead + AsyncBufReadExt + Unpin)) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    read.take(LONGEST_MESSAGE)
        .read_until(b'\n', &mut line)
        .await
        .ok()?;
    (line.pop() == Some(b'\n')).then_some(line)
}

fn receive(mut message: Value, waiting: &Waiting, tell: &impl Fn(Message)) {
    if let Some(event) = message.get("event") {
        if event == "state" {
            tell(Message::State { state: message });
        }
        return;
    }
    let Some(sender) = message["id"]
        .as_u64()
        .and_then(|id| waiting.lock().unwrap().remove(&id))
    else {
        return;
    };
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let _ = sender.send(if message["ok"] == true {
        Ok(message.take())
    } else {
        Err(Failure {
            code: text(&message["error"]),
            message: text(&message["message"]),
        })
    });
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    use super::*;

    fn connected() -> (Service, BufReader<DuplexStream>, UnboundedReceiver<Message>) {
        let (ours, theirs) = tokio::io::duplex(4096);
        let (sender, messages) = unbounded_channel();
        let service = Service::new(Box::new(ours), move |message| {
            let _ = sender.send(message);
        });
        (service, BufReader::new(theirs), messages)
    }

    async fn read(server: &mut BufReader<DuplexStream>) -> Value {
        let mut line = String::new();
        server.read_line(&mut line).await.unwrap();
        serde_json::from_str(&line).unwrap()
    }

    async fn write(server: &mut BufReader<DuplexStream>, value: Value) {
        server.write_all(format!("{value}\n").as_bytes()).await.unwrap();
    }

    #[tokio::test]
    async fn answers_find_their_requests() {
        let (service, mut server, mut messages) = connected();
        let (on, off) = (Request::On {}, Request::Off {});
        let serve = async {
            let (first, second) = (read(&mut server).await, read(&mut server).await);
            assert_eq!((&first["do"], &second["do"]), (&json!("on"), &json!("off")));
            write(&mut server, json!({"event": "state", "power": "off"})).await;
            write(&mut server, json!({"event": "later", "x": 1})).await;
            write(&mut server, json!({"id": 99, "ok": true})).await;
            write(
                &mut server,
                json!({"id": second["id"], "ok": false, "error": "limit", "message": "m"}),
            )
            .await;
            write(&mut server, json!({"id": first["id"], "ok": true, "n": 5})).await;
        };
        let (on, off, ()) = tokio::join!(service.ask(&on), service.ask(&off), serve);
        assert_eq!(on.unwrap()["n"], 5);
        assert_eq!(off.unwrap_err(), Failure::new("limit", "m"));
        assert!(matches!(messages.recv().await, Some(Message::State { state }) if state["power"] == "off"));
        assert!(messages.try_recv().is_err());
    }

    #[tokio::test]
    async fn the_end_of_the_service_is_told() {
        let (service, mut server, mut messages) = connected();
        let request = Request::On {};
        let (answer, ()) = tokio::join!(service.ask(&request), async {
            read(&mut server).await;
            drop(server);
        });
        assert_eq!(answer.unwrap_err().code, "service_gone");
        assert_eq!(messages.recv().await, Some(Message::Gone));
        assert_eq!(service.ask(&request).await.unwrap_err().code, "service_gone");
    }

    #[tokio::test]
    async fn dropping_it_closes_the_connection() {
        let (service, mut server, _messages) = connected();
        drop(service);
        assert_eq!(server.read_line(&mut String::new()).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn another_version_is_refused() {
        let (service, mut server, _messages) = connected();
        let (answer, ()) = tokio::join!(service.hello(), async {
            let hello = read(&mut server).await;
            assert_eq!(hello["protocol"], PROTOCOL);
            write(
                &mut server,
                json!({"id": hello["id"], "ok": true, "version": "0.0.1"}),
            )
            .await;
        });
        assert_eq!(answer.unwrap_err().code, "version_mismatch");
    }

    #[tokio::test]
    async fn a_request_that_is_too_long_is_not_sent() {
        let (service, _server, _messages) = connected();
        let request = Request::SetName {
            name: "a".repeat(LONGEST_REQUEST),
        };
        assert_eq!(service.ask(&request).await.unwrap_err().code, "bad_request");
    }

    #[tokio::test]
    async fn nonsense_ends_the_connection() {
        let (_service, mut server, mut messages) = connected();
        server.write_all(b"hello\n").await.unwrap();
        assert_eq!(messages.recv().await, Some(Message::Gone));
    }
}
