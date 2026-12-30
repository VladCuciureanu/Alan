//! The internet part: everything around rooms, friends and relays, in a process without rights. What needs some, it asks
//! the other part for.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    net::Ipv4Addr,
    os::windows::io::FromRawHandle,
    sync::{Arc, Mutex},
};

use alan_core::{Id, Secret, desk::Desk, envelope::Envelope, filter::Port};
use alan_net::{
    adapter::Adapter,
    daemon::{Daemon, Options},
    firewall::Firewall,
    https::Certifier,
    names::SystemNames,
    node::Https,
    pipe::serve_connection,
    store::{Settings, StoreError},
    util::lock,
    vault::{Loaded, RegistryChange, Terms, Vault},
};
use anyhow::{Context, Result, anyhow};
use iroh::{Endpoint, endpoint::presets};
use serde::de::DeserializeOwned;

use crate::{
    calls::Caller,
    channel, clients,
    guard::{Ask, Saved, Trouble},
    packets, run,
};

/// The handles are numbers of inherited ones: for calls, for the windows, and for the log. `desk`: for tests.
pub fn run([calls, windows, log]: [&str; 3], desk: Option<&str>) -> Result<()> {
    let number = |text: &str| text.parse::<usize>().context("not a handle");
    let (calls, windows) = (number(calls)?, number(windows)?);
    // SAFETY: inherited for this, and used by nobody else.
    let log = unsafe { File::from_raw_handle(number(log)? as _) };
    tracing_subscriber::fmt()
        .with_env_filter(run::filter())
        .with_ansi(false)
        .with_writer(Mutex::new(log))
        .init();
    // SAFETY: as above.
    let caller = Arc::new(Other(Caller::start(move || unsafe {
        channel::inherited(calls)
    })?));
    let options = Options {
        vault: Arc::new(FarVault {
            other: caller.clone(),
            rooms: Mutex::default(),
        }),
        desk: desk.map(String::from),
        port: 0,
        external: vec![],
        endpoint: Box::new(|| Endpoint::builder(presets::N0)),
        relays: true,
        adapter: {
            let other = caller.clone();
            Box::new(move |_, ip| open_adapter(&other, ip))
        },
        names: Box::new(FarNames(caller.clone())),
        firewall: Box::new(FarFirewall(caller.clone())),
        https: Https {
            certifier: Some(Arc::new(FarAuthority(caller))),
            site: None,
        },
        persistent: false,
    };
    run::block_on(async {
        // SAFETY: as above.
        let windows = unsafe { channel::inherited(windows) }?;
        let daemon = Daemon::new(options)?;
        daemon.start();
        let serve = |stream, admin| serve_connection(daemon.clone(), stream, admin);
        // Ends when the other part wants to.
        let result = clients::accept(windows, serve).await;
        daemon.stop().await;
        result.context("the connection to the other part")
    })
}

struct Other(Caller);

impl Other {
    fn ask<T: DeserializeOwned>(&self, ask: &Ask) -> Result<T, Trouble> {
        match self.0.call(ask) {
            Ok(answer) => answer,
            Err(e) => Err(StoreError::Lost(format!("{e:#}")).into()),
        }
    }

    fn get<T: DeserializeOwned>(&self, ask: &Ask) -> Result<T> {
        self.ask(ask).map_err(|e| match e {
            Trouble::Store(e) => e.into(),
            Trouble::Other(e) => anyhow!(e),
        })
    }

    fn do_it(&self, ask: &Ask) -> Result<()> {
        self.get(ask)
    }
}

fn open_adapter(other: &Other, ip: Ipv4Addr) -> Result<Adapter> {
    let number: usize = other.get(&Ask::OpenAdapter(ip))?;
    // SAFETY: made for this process by the other part, and used by nobody else.
    Ok(packets::adapter(unsafe { channel::inherited(number) }?))
}

struct FarNames(Arc<Other>);

impl SystemNames for FarNames {
    fn set(&self) -> Result<()> {
        self.0.do_it(&Ask::SetNames)
    }

    fn clear(&self) {
        let _ = self.0.do_it(&Ask::ClearNames);
    }
}

struct FarFirewall(Arc<Other>);

impl Firewall for FarFirewall {
    fn set(&self, hosted: &BTreeSet<Port>, relay: Option<u16>) -> Result<()> {
        let hosted = hosted.clone();
        self.0.do_it(&Ask::SetFirewall { hosted, relay })
    }

    fn clear(&self) {
        let _ = self.0.do_it(&Ask::ClearFirewall);
    }
}

struct FarAuthority(Arc<Other>);

impl Certifier for FarAuthority {
    fn certify(&self, key: &[u8], names: &[String]) -> Result<Vec<Vec<u8>>> {
        let (key, names) = (key.to_vec(), names.to_vec());
        self.0.get(&Ask::Certify { key, names })
    }
}

struct FarVault {
    other: Arc<Other>,
    /// Whether the key of a room is there. The window's state asks all the time.
    rooms: Mutex<BTreeMap<Id, bool>>,
}

type Stored<T> = Result<T, StoreError>;

impl FarVault {
    fn ask<T: DeserializeOwned>(&self, ask: &Ask) -> Stored<T> {
        self.other.ask(ask).map_err(|e| match e {
            Trouble::Store(e) => e,
            Trouble::Other(e) => StoreError::Lost(e),
        })
    }
}

/// Only what is JSON is stored and signed.
fn text(bytes: &[u8]) -> Stored<String> {
    let text = std::str::from_utf8(bytes);
    Ok(text.map_err(|_| alan_core::Refused::BadPayload)?.into())
}

impl Vault for FarVault {
    fn load(&self) -> Stored<Loaded> {
        let saved: Saved = self.ask(&Ask::Load)?;
        Ok(Loaded {
            device: Secret::from_bytes(&saved.device),
            settings: saved.settings,
            rooms: saved.rooms.map(String::into_bytes),
        })
    }

    fn save_rooms(&self, rooms: &[u8]) -> Stored<()> {
        self.ask(&Ask::SaveRooms(text(rooms)?))
    }

    fn save_settings(&self, settings: &Settings) -> Stored<()> {
        self.ask(&Ask::SaveSettings(settings.clone()))
    }

    fn has_room_key(&self, room: &Id) -> Stored<bool> {
        if let Some(known) = lock(&self.rooms).get(room) {
            return Ok(*known);
        }
        let has = self.ask(&Ask::HasRoomKey(*room))?;
        lock(&self.rooms).insert(*room, has);
        Ok(has)
    }

    fn create_room_key(&self, desk: &Desk) -> Stored<(Id, String)> {
        let new: (Id, String) = self.ask(&Ask::CreateRoomKey(desk.clone()))?;
        lock(&self.rooms).insert(new.0, true);
        Ok(new)
    }

    fn restore_room_key(&self, key: &Secret) -> Stored<()> {
        let () = self.ask(&Ask::RestoreRoomKey(key.to_bytes()))?;
        lock(&self.rooms).insert(key.id(), true);
        Ok(())
    }

    fn delete_room_key(&self, room: &Id) -> Stored<()> {
        lock(&self.rooms).remove(room);
        self.ask(&Ask::DeleteRoomKey(*room))
    }

    fn sign(&self, room: &Id, kind: &str, payload: &[u8]) -> Stored<[u8; 64]> {
        let signature: Vec<u8> = self.ask(&Ask::Sign {
            room: *room,
            kind: kind.into(),
            payload: text(payload)?,
        })?;
        signature
            .try_into()
            .map_err(|_| StoreError::Lost("not a signature".into()))
    }

    fn has_owner_key(&self, desk: &Id) -> Stored<bool> {
        self.ask(&Ask::HasOwnerKey(*desk))
    }

    fn create_owner_key(&self, desk: &Desk, setup: &Id) -> Stored<(Id, String)> {
        let (desk, setup) = (desk.clone(), *setup);
        self.ask(&Ask::CreateOwnerKey { desk, setup })
    }

    fn backup_again(&self, desk: &Desk, setup: &Secret) -> Stored<Option<String>> {
        let (desk, setup) = (desk.clone(), setup.to_bytes());
        self.ask(&Ask::BackupAgain { desk, setup })
    }

    fn backup_kept(&self, desk: &Id) -> Stored<()> {
        self.ask(&Ask::BackupKept(*desk))
    }

    fn restore_owner_key(&self, desk: &Id, key: &Secret) -> Stored<bool> {
        let (desk, key) = (*desk, key.to_bytes());
        self.ask(&Ask::RestoreOwnerKey { desk, key })
    }

    fn delete_owner_key(&self, desk: &Id) -> Stored<()> {
        self.ask(&Ask::DeleteOwnerKey(*desk))
    }

    fn owner_proof(&self, desk: &Id) -> Stored<String> {
        self.ask(&Ask::OwnerProof(*desk))
    }

    fn sign_pass(&self, desk: &Id, terms: &Terms) -> Stored<Envelope> {
        let (desk, terms) = (*desk, terms.clone());
        self.ask(&Ask::SignPass { desk, terms })
    }

    fn sign_registry(
        &self,
        desk: &Id,
        change: &RegistryChange,
        on_top_of: Option<&Envelope>,
    ) -> Stored<Envelope> {
        self.ask(&Ask::SignRegistry {
            desk: *desk,
            change: change.clone(),
            on_top_of: on_top_of.cloned(),
        })
    }
}
