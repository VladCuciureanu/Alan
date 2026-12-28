//! A relay for the members of the owner's rooms, to run on a PC or a small server.
//!
//! Plain HTTP: the traffic it passes on is encrypted between the members, and iroh proves who connects. Somebody on
//! the way can see who talks to whom, as the relay itself can.

use std::{
    collections::HashSet,
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

use alan_core::{
    Id,
    rooms::{Room, Rooms},
};
use anyhow::{Context, Result};
use http_body_util::Empty;
use hyper::{Method, StatusCode};
use iroh::endpoint::IncomingAddr;
use iroh_relay::server::{
    Access, AccessControl, ClientRequest,
    http_server::{BytesBody, Handlers, RelayService},
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::watch,
    task::JoinSet,
};
use tracing::info;

use crate::{
    book::Book,
    limits::{Places, Source},
    util::{endpoint_id, id_of, unix_now},
};

pub const PORT: u16 = 3340;
/// How iroh asks whether a relay works.
const PROBE: &str = "/ping";

/// For those who have not proved yet that they are members.
const AT_THE_DOOR: usize = 512;
const AT_THE_DOOR_PER_SOURCE: usize = 128;
const SURE: Duration = Duration::from_secs(1);
const ESTABLISH: Duration = Duration::from_secs(5);
/// Rooms expire without a change.
const REFRESH: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Default)]
struct Members(Arc<RwLock<HashSet<Id>>>);

impl Members {
    fn set(&self, new: &HashSet<Id>) {
        if let Ok(mut ids) = self.0.write() {
            ids.clone_from(new);
        }
    }
}

impl AccessControl for Members {
    async fn on_connect(&self, request: &ClientRequest) -> Access {
        let id = id_of(&request.endpoint_id());
        if self.0.read().is_ok_and(|ids| ids.contains(&id)) {
            return Access::Allow;
        }
        Access::Deny {
            reason: Some("not a member".into()),
        }
    }
}

/// Which rooms' members a relay serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum For {
    /// Those whose key is here.
    OwnRooms,
    AllRooms,
}

/// The members of rooms that are alive.
fn members(book: &Book, whose: For) -> HashSet<Id> {
    let Some(rooms) = book.snapshot() else {
        return HashSet::new();
    };
    let own = |room: &&Room| whose == For::AllRooms || book.signer(&room.id()).id() == room.id();
    let members = |room: &Room| Rooms::members(&rooms, room).into_iter().map(|m| m.id);
    let alive = rooms.rooms().filter(|r| r.is_alive(unix_now()));
    alive.filter(own).flat_map(members).collect()
}

/// Runs until the server fails. `running` has the port while it listens.
pub async fn serve(
    book: Arc<Book>,
    whose: For,
    port: u16,
    running: &watch::Sender<Option<u16>>,
) -> Result<()> {
    let ids = Members::default();
    let mut current = members(&book, whose);
    ids.set(&current);
    let service = RelayService::builder()
        .access(Arc::new(ids.clone()))
        .handlers(pages())
        .build()?;
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))
        .await
        .with_context(|| format!("cannot start the relay on TCP port {port}"))?;
    let _running = Running(service.clone(), running);
    running.send_replace(Some(port));
    info!("this device is a relay on TCP port {port}");

    let door = Places::new(AT_THE_DOOR, AT_THE_DOOR_PER_SOURCE, SURE);
    let mut guests = JoinSet::new();
    let mut changed = book.subscribe();
    let mut refresh = tokio::time::interval(REFRESH);
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, from)) => {
                    guests.spawn(greet(service.clone(), door.clone(), stream, from));
                    continue;
                }
                Err(_) => {
                    // Such as too many open files.
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            },
            Some(_) = guests.join_next() => continue,
            _ = changed.changed() => {}
            _ = refresh.tick() => {}
        }
        let new = members(&book, whose);
        if new != current {
            ids.set(&new);
            for gone in current.difference(&new).filter_map(endpoint_id) {
                service.clients().disconnect(gone, None);
            }
            current = new;
        }
    }
}

/// Dropped when the relay ends, whatever ends it.
struct Running<'a>(RelayService, &'a watch::Sender<Option<u16>>);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.1.send_replace(None);
        let service = self.0.clone();
        tokio::spawn(async move { service.shutdown().await });
    }
}

/// iroh limits neither how many wait at the door nor tells who has passed, so a place is held a little longer than the
/// answer to the first request takes. Whoever has passed is not affected by losing it.
async fn greet(service: RelayService, door: Arc<Places>, stream: TcpStream, from: SocketAddr) {
    let Some(source) = Source::of(&IncomingAddr::Ip(from)) else {
        return;
    };
    let Some(place) = door.enter(source, Instant::now()) else {
        return;
    };
    let work = async {
        service.handle_connection(stream, None, ESTABLISH).await;
        tokio::time::sleep(SURE).await;
    };
    tokio::select! {
        () = work => {}
        () = place.lost() => {}
    }
}

/// What iroh asks a relay before it uses it.
fn pages() -> Handlers {
    let mut pages = Handlers::default();

    for path in ["/", PROBE] {
        pages.insert(
            (Method::GET, path),
            Box::new(|_, response| {
                Ok(response
                    .status(StatusCode::OK)
                    .body(Box::new(Empty::new()) as BytesBody)?)
            }),
        );
    }
    pages
}

/// Where the relay listens for an address that others are told.
pub fn port_of(url: &str) -> u16 {
    let host_and_port = url.split("//").nth(1).unwrap_or(url).trim_end_matches('/');
    let port = host_and_port
        .rsplit_once(':')
        .and_then(|(_, port)| port.parse().ok());
    match url.starts_with("http://") {
        true => port.unwrap_or(80),
        // Something in front of it handles the certificate.
        false => PORT,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_port_comes_from_the_address() {
        assert_eq!(super::port_of("http://pc.example:4000"), 4000);
        assert_eq!(super::port_of("http://pc.example:4000/"), 4000);
        assert_eq!(super::port_of("http://pc.example"), 80);
        assert_eq!(super::port_of("https://pc.example"), 3340);
        assert_eq!(super::port_of("https://pc.example:4000"), 3340);
    }
}
