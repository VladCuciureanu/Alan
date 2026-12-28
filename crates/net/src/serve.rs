//! A relay for the members of the owner's rooms, to run on a PC or a small server.
//!
//! Plain HTTP: the traffic it passes on is encrypted between the members, and iroh proves who connects. Somebody on
//! the way can see who talks to whom, as the relay itself can.

use std::{
    collections::HashSet,
    net::Ipv4Addr,
    sync::{Arc, RwLock},
    time::Duration,
};

use alan_core::{
    Id,
    rooms::{Room, Rooms},
};
use anyhow::{Context, Result};
use iroh_relay::server::{Access, AccessControl, ClientRequest, RelayConfig, Server, ServerConfig};
use tracing::info;

use crate::{
    book::Book,
    util::{id_of, unix_now},
};

pub const PORT: u16 = 3340;

#[derive(Debug, Clone, Default)]
struct Members(Arc<RwLock<HashSet<Id>>>);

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

/// Runs until the server fails.
///
/// Somebody who is removed while connected stays connected to the relay, but no member answers them.
pub async fn serve(book: Arc<Book>, whose: For, port: u16) -> Result<()> {
    let ids = Members::default();
    let mut relay = RelayConfig::new((Ipv4Addr::UNSPECIFIED, port));
    relay.access = Arc::new(ids.clone());
    let mut config = ServerConfig::default();
    config.relay = Some(relay);
    let mut server = Server::spawn(config).await.context("cannot start the relay")?;
    info!("this device is a relay on TCP port {port}");
    let mut changed = book.subscribe();
    loop {
        let current = members(&book, whose);
        if let Ok(mut ids) = ids.0.write() {
            *ids = current;
        }
        tokio::select! {
            result = server.join() => return result?.context("the relay stopped"),
            _ = changed.changed() => {}
            // Rooms expire without a change.
            () = tokio::time::sleep(Duration::from_secs(30)) => {}
        }
    }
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
