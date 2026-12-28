//! A dishonest member, for the harness only. It speaks Alan's protocol with its own key, but has no filter at all:
//! what its system puts into the adapter goes out as it is, and everything that arrives is taken. It claims all rooms,
//! shows the documents it has, dials everybody in them and never gives up. So a packet that does not arrive was
//! stopped by the receiver, not by the sender's good manners.
//!
//!     evil <state folder of a member> <status file> [<key file of an outsider> <its address>]

use std::{
    collections::{BTreeMap, HashMap},
    net::Ipv4Addr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use alan_core::{Id, RootKeys, envelope::Envelope, rooms::Rooms};
use alan_net::{
    adapter,
    store::{KeyFiles, KeyStore},
    util::{endpoint_id, endpoint_key, id_of},
};
use anyhow::{Context, Result};
use iroh::{Endpoint, EndpointAddr, endpoint::{Connection, presets}};
use serde_json::{Value, json};

const ALPN: &[u8] = b"alan/2";
type All = Arc<Mutex<HashMap<Id, (Connection, Instant)>>>;

fn frame(json: &Value) -> Vec<u8> {
    let json = json.to_string();
    [&(json.len() as u32).to_be_bytes()[..], json.as_bytes()].concat()
}

struct Evil {
    all: All,
    rooms: Vec<Id>,
    documents: Vec<Envelope>,
    to_system: tokio::sync::mpsc::Sender<Vec<u8>>,
}

impl Evil {
    fn keep(self: &Arc<Self>, connection: Connection) {
        let id = id_of(&connection.remote_id());
        self.all.lock().unwrap().insert(id, (connection.clone(), Instant::now()));
        let (evil, c) = (self.clone(), connection.clone());
        tokio::spawn(async move {
            let mut stream = c.open_uni().await?;
            stream.write_all(&frame(&json!({"hello": {"protocol": 2, "rooms": evil.rooms}}))).await?;
            for document in &evil.documents {
                stream.write_all(&frame(&json!({"doc": document}))).await?;
            }
            c.closed().await;
            anyhow::Ok(())
        });
        let evil = self.clone();
        tokio::spawn(async move {
            let reason = loop {
                match connection.read_datagram().await {
                    Ok(p) => drop(evil.to_system.try_send(p.to_vec())),
                    Err(e) => break e,
                }
            };
            eprintln!("closed by {id:?}: {reason}");
            let mut all = evil.all.lock().unwrap();
            if all.get(&id).is_some_and(|(c, _)| c.stable_id() == connection.stable_id()) {
                all.remove(&id);
            }
        });
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let folder = PathBuf::from(&args[1]);
    let saved = std::fs::read(folder.join("rooms.json"))?;
    let keys = &serde_json::from_slice::<Value>(&saved)?["keys"];
    let key = |name: &str| -> Result<Id> { Ok(keys[name].as_str().context("keys")?.parse()?) };
    let keys = RootKeys { alan: key("alan")?, address: key("address")? };
    let member = KeyFiles(folder).read("device")?.context("no key")?;
    let rooms = Rooms::restore(&saved, keys, member.id())?;
    let (key, ip): (_, Ipv4Addr) = match args.get(3) {
        Some(folder) => (KeyFiles(folder.into()).read("device")?.context("no key")?, args[4].parse()?),
        None => (member, rooms.ip()),
    };
    let me = key.id();
    let everybody = rooms.rooms().flat_map(|r| rooms.members(r));
    let peers: BTreeMap<Id, Ipv4Addr> = everybody.filter(|m| m.id != me).map(|m| (m.id, m.ip)).collect();
    let mut tun = adapter::open(&me, ip)?;
    let endpoint = Endpoint::builder(presets::N0).secret_key(endpoint_key(&key)).alpns(vec![ALPN.to_vec()]).bind().await?;
    let evil = Arc::new(Evil {
        all: All::default(),
        rooms: rooms.rooms().map(|r| r.id()).collect(),
        documents: rooms.rooms().flat_map(|r| r.documents()).collect(),
        to_system: tun.to_system.clone(),
    });

    for id in peers.keys().copied() {
        let (endpoint, evil) = (endpoint.clone(), evil.clone());
        tokio::spawn(async move {
            let address = EndpointAddr::new(endpoint_id(&id).unwrap());
            loop {
                if !evil.all.lock().unwrap().contains_key(&id) {
                    let attempt = endpoint.connect(address.clone(), ALPN);
                    match tokio::time::timeout(Duration::from_secs(20), attempt).await {
                        Ok(Ok(c)) => evil.keep(c),
                        Ok(Err(e)) => eprintln!("cannot connect to {id:?}: {e:#}"),
                        Err(_) => eprintln!("cannot connect to {id:?}: timeout"),
                    }
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        });
    }
    let (accepting, of_accept) = (endpoint.clone(), evil.clone());
    tokio::spawn(async move {
        while let Some(incoming) = accepting.accept().await {
            let evil = of_accept.clone();
            tokio::spawn(async move {
                if let Ok(c) = incoming.await {
                    evil.keep(c);
                }
            });
        }
    });
    let (all, addresses, file) = (evil.all.clone(), peers.clone(), args[2].clone());
    tokio::spawn(async move {
        loop {
            // Strangers are thrown out after five seconds: what lasts longer was let in.
            let lasting: Vec<Ipv4Addr> = {
                let all = all.lock().unwrap();
                let old = all.iter().filter(|(_, (_, since))| since.elapsed() > Duration::from_secs(8));
                old.filter_map(|(id, _)| addresses.get(id).copied()).collect()
            };
            let _ = std::fs::write(&file, json!(lasting).to_string());
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
    while let Some(packet) = tun.from_system.recv().await {
        let to = packet.get(16..20).map(|b| Ipv4Addr::new(b[0], b[1], b[2], b[3]));
        let target = peers.iter().find(|(_, ip)| Some(**ip) == to).map(|(id, _)| *id);
        // An address that belongs to nobody goes to everybody: perhaps one of them passes it on.
        for (id, (c, _)) in evil.all.lock().unwrap().iter() {
            if target.is_none_or(|t| t == *id) {
                let _ = c.send_datagram(packet.clone().into());
            }
        }
    }
    Ok(())
}
