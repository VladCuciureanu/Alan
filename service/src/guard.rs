//! The part with rights: what it does for the internet part, and what it refuses. The internet part may have been taken
//! over, so every request is checked here again.

use std::{
    collections::BTreeSet,
    net::Ipv4Addr,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use alan_core::{
    Id, Secret,
    addresses::home,
    desk::Desk,
    envelope::Envelope,
    filter::{NEVER_OPEN, Port},
};
use alan_net::{
    adapter::Adapter,
    commands::Request,
    firewall::Firewall,
    names::SystemNames,
    store::{Settings, StoreError},
    util::lock,
    vault::{LocalVault, RegistryChange, Terms, Vault},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::{runtime::Handle as Runtime, task::JoinHandle};
use tracing::warn;

use crate::{authority::OwnAuthority, channel, packets, sandbox::Sandboxed};

/// What the internet part can ask for. There is nothing else.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Ask {
    Load,
    SaveRooms(String),
    SaveSettings(Settings),
    HasRoomKey(Id),
    /// For a room at this front desk, which the backup code names.
    CreateRoomKey(Desk),
    /// From its backup code, which the user has given to the internet part.
    RestoreRoomKey([u8; 32]),
    DeleteRoomKey(Id),
    HasOwnerKey(Id),
    CreateOwnerKey {
        desk: Desk,
        setup: Id,
    },
    /// The backup code that the user has not kept yet, for whoever has the setup link.
    BackupAgain {
        desk: Desk,
        setup: [u8; 32],
    },
    BackupKept(Id),
    /// As above, for a front desk that has none here.
    RestoreOwnerKey {
        desk: Id,
        key: [u8; 32],
    },
    DeleteOwnerKey(Id),
    /// For this device only.
    OwnerProof(Id),
    Sign {
        room: Id,
        kind: String,
        payload: String,
    },
    SignRegistry {
        desk: Id,
        change: RegistryChange,
        on_top_of: Option<Envelope>,
    },
    SignPass {
        desk: Id,
        terms: Terms,
    },
    OpenAdapter(Ipv4Addr),
    SetNames,
    ClearNames,
    SetFirewall {
        hosted: BTreeSet<Port>,
        relay: Option<u16>,
    },
    ClearFirewall,
    /// A site's key, for the browsers of this PC.
    Certify {
        key: Vec<u8>,
        names: Vec<String>,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trouble {
    Store(StoreError),
    Other(String),
}

impl From<StoreError> for Trouble {
    fn from(e: StoreError) -> Self {
        Trouble::Store(e)
    }
}

impl From<anyhow::Error> for Trouble {
    fn from(e: anyhow::Error) -> Self {
        Trouble::Other(format!("{e:#}"))
    }
}

/// `Load`, with everything as text.
#[derive(Serialize, Deserialize)]
pub struct Saved {
    pub device: [u8; 32],
    pub settings: Settings,
    pub rooms: Option<String>,
}

type OpenAdapter = dyn Fn(&Id, Ipv4Addr) -> Result<Adapter> + Send + Sync;

pub struct Guard {
    pub vault: LocalVault,
    pub adapter: Box<OpenAdapter>,
    pub names: Box<dyn SystemNames>,
    pub firewall: Box<dyn Firewall>,
    pub authority: Option<OwnAuthority>,
    pub grants: Grants,
    /// The internet part, once it runs.
    pub child: Arc<OnceLock<Sandboxed>>,
    pub carrying: Mutex<Option<JoinHandle<()>>>,
    pub runtime: Runtime,
}

impl Guard {
    /// On a thread that may wait.
    pub fn answer(&self, ask: Ask) -> std::result::Result<Value, Trouble> {
        let json = |v: serde_json::Result<Value>| v.map_err(|e| Trouble::Other(e.to_string()));
        Ok(match ask {
            Ask::Load => {
                let loaded = self.vault.load()?;
                let rooms = loaded.rooms.map(String::from_utf8).transpose();
                json(serde_json::to_value(Saved {
                    device: loaded.device.to_bytes(),
                    settings: loaded.settings,
                    rooms: rooms.map_err(|e| Trouble::Other(e.to_string()))?,
                }))?
            }
            Ask::SaveRooms(rooms) => self.vault.save_rooms(rooms.as_bytes())?.into(),
            Ask::SaveSettings(settings) => self.vault.save_settings(&settings)?.into(),
            Ask::HasRoomKey(room) => self.vault.has_room_key(&room)?.into(),
            Ask::CreateRoomKey(desk) => json(serde_json::to_value(self.vault.create_room_key(&desk)?))?,
            Ask::RestoreRoomKey(key) => self.vault.restore_room_key(&Secret::from_bytes(&key))?.into(),
            Ask::HasOwnerKey(desk) => self.vault.has_owner_key(&desk)?.into(),
            Ask::CreateOwnerKey { desk, setup } => {
                json(serde_json::to_value(self.vault.create_owner_key(&desk, &setup)?))?
            }
            Ask::BackupAgain { desk, setup } => {
                let setup = Secret::from_bytes(&setup);
                self.vault.backup_again(&desk, &setup)?.into()
            }
            Ask::BackupKept(desk) => self.vault.backup_kept(&desk)?.into(),
            Ask::RestoreOwnerKey { desk, key } => {
                let key = Secret::from_bytes(&key);
                self.vault.restore_owner_key(&desk, &key)?.into()
            }
            Ask::DeleteOwnerKey(desk) => self.vault.delete_owner_key(&desk)?.into(),
            Ask::OwnerProof(desk) => self.vault.owner_proof(&desk)?.into(),
            Ask::DeleteRoomKey(room) => self.vault.delete_room_key(&room)?.into(),
            Ask::Sign { room, kind, payload } => {
                self.vault.sign(&room, &kind, payload.as_bytes())?.to_vec().into()
            }
            Ask::SignRegistry {
                desk,
                change,
                on_top_of,
            } => {
                // Whoever has the key can make this device an owner anyway.
                if change != RegistryChange::Join && !self.grants.allow(&desk, &change) {
                    warn!("an owner key was to sign something that no administrator asked for: refused");
                    return Err(StoreError::Refused(alan_core::Refused::NotAllowed).into());
                }
                let signed = self.vault.sign_registry(&desk, &change, on_top_of.as_ref())?;
                json(serde_json::to_value(signed))?
            }
            Ask::SignPass { desk, terms } => {
                json(serde_json::to_value(self.vault.sign_pass(&desk, &terms)?))?
            }
            Ask::OpenAdapter(ip) => self.open_adapter(ip)?.into(),
            Ask::SetNames => self.names.set()?.into(),
            Ask::ClearNames => {
                self.names.clear();
                Value::Null
            }
            Ask::SetFirewall { hosted, relay } => {
                check_ports(&hosted, relay)?;
                self.firewall.set(&hosted, relay)?.into()
            }
            Ask::ClearFirewall => {
                self.firewall.clear();
                Value::Null
            }
            Ask::Certify { key, names } => {
                let authority = self.authority.as_ref().context("this PC has no authority")?;
                json(serde_json::to_value(authority.certify(&key, &names)?))?
            }
        })
    }

    /// The number that the new pipe for packets has in the internet part.
    fn open_adapter(&self, ip: Ipv4Addr) -> Result<usize> {
        let device = self.vault.load()?.device.id();
        ensure!(ip == home(&device), "{ip} is not the address of this device");
        let child = self.child.get().context("nobody is there to use the adapter")?;
        let mut carrying = lock(&self.carrying);
        self.runtime.block_on(async {
            if let Some(before) = carrying.take() {
                // There can be only one of its name.
                before.abort();
                let _ = before.await;
            }
            let adapter = (self.adapter)(&device, ip)?;
            let (ours, theirs) = channel::pair().await?;
            let number = child.give(theirs)?;
            *carrying = Some(tokio::spawn(async move {
                if let Err(e) = packets::carry(adapter, ip, ours).await {
                    warn!("the adapter's packets: {e}");
                }
            }));
            Ok(number)
        })
    }
}

fn check_ports(hosted: &BTreeSet<Port>, relay: Option<u16>) -> Result<()> {
    const MOST: usize = 1024;
    let refused = |port: u16| port == 0 || NEVER_OPEN.contains(&port);
    let wrong = |port: &Port| matches!(port, Port::Tcp(p) | Port::Udp(p) if refused(*p));
    ensure!(
        hosted.len() <= MOST && !hosted.iter().any(wrong) && !relay.is_some_and(refused),
        "these ports are never opened"
    );
    Ok(())
}

/// What administrators have just asked for, as the part with rights has seen it itself. Only that is signed with an
/// owner key, whatever the internet part says.
#[derive(Clone, Default)]
pub struct Grants(Arc<Mutex<Vec<Granted>>>);

struct Granted {
    desk: Id,
    change: RegistryChange,
    since: Instant,
}

impl Grants {
    /// Another admin may be faster, and then it is signed again on top of theirs.
    const VALID: Duration = Duration::from_secs(60);
    const LONGEST: usize = 64 * 1024;

    fn allow(&self, desk: &Id, change: &RegistryChange) -> bool {
        let mut all = lock(&self.0);
        all.retain(|g| g.since.elapsed() < Self::VALID);
        all.iter().any(|g| g.desk == *desk && g.change == *change)
    }

    fn grant(&self, line: &[u8]) {
        let Ok(Value::Object(mut request)) = serde_json::from_slice(line) else {
            return;
        };
        request.remove("id");
        if let Ok(request) = Request::parse(request.into())
            && let Some((desk, change)) = request.registry_change()
        {
            let since = Instant::now();
            lock(&self.0).push(Granted { desk, change, since });
        }
    }

    /// Reads along with one connection, but only if it is an administrator's.
    pub fn reader(&self, admin: bool) -> impl FnMut(&[u8]) + Send + use<> {
        let grants = self.clone();
        let mut line = Vec::new();
        move |piece| {
            if !admin {
                return;
            }
            for part in piece.split_inclusive(|b| *b == b'\n') {
                // The internet part ends the connection at a line that is longer.
                if line.len() + part.len() <= Self::LONGEST {
                    line.extend_from_slice(part);
                }
                if part.ends_with(b"\n") {
                    grants.grant(&line);
                    line.clear();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn ban(n: u8) -> RegistryChange {
        RegistryChange::Ban {
            device: Id::from_bytes([n; 32]),
            banned: true,
        }
    }

    fn at(n: u8) -> Id {
        Id::from_bytes([n; 32])
    }

    /// For the front desk 9.
    fn line(n: u8) -> String {
        let device = Id::from_bytes([n; 32]);
        format!(
            "{}\n",
            json!({"id": 1, "do": "admin_ban", "desk": at(9), "device": device, "banned": true})
        )
    }

    #[test]
    fn only_what_an_administrator_asked_for_is_granted() {
        let grants = Grants::default();
        grants.reader(false)(line(1).as_bytes());
        assert!(!grants.allow(&at(9), &ban(1)));

        let mut read = grants.reader(true);
        let text = format!("{}{}", json!({"id": 1, "do": "hello", "protocol": 2}), "\n") + &line(2);
        for byte in text.as_bytes() {
            assert!(!grants.allow(&at(9), &ban(2)));
            read(&[*byte]);
        }
        assert!(grants.allow(&at(9), &ban(2)) && grants.allow(&at(9), &ban(2)));
        assert!(!grants.allow(&at(9), &ban(3)));
        let other_way = RegistryChange::Ban {
            device: Id::from_bytes([2; 32]),
            banned: false,
        };
        assert!(!grants.allow(&at(9), &other_way));
        assert!(!grants.allow(&at(8), &ban(2)), "another front desk");
        let rules = json!({"id": 1, "do": "desk_rules", "desk": at(9), "invites_let_in": false});
        read(format!("{rules}\n").as_bytes());
        assert!(grants.allow(&at(9), &RegistryChange::InvitesLetIn(false)));
        assert!(!grants.allow(&at(9), &RegistryChange::InvitesLetIn(true)));
    }

    /// What a taken-over internet part would try. Its process is tried in tests/sandbox.rs.
    #[tokio::test]
    async fn the_keys_are_neither_given_nor_misused() {
        let dir = tempfile::tempdir().unwrap();
        let keys = Arc::new(crate::keys::ProtectedKeys(dir.path().into()));
        let vault = LocalVault::open(dir.path(), keys).unwrap();
        vault.load().unwrap();
        let guard = Guard {
            vault,
            adapter: Box::new(|_, _| panic!("no adapter without the internet part")),
            names: Box::new(alan_net::names::NoSystemNames),
            firewall: Box::new(alan_net::firewall::NoFirewall),
            authority: Some(OwnAuthority::open(dir.path()).unwrap()),
            grants: Grants::default(),
            child: Arc::default(),
            carrying: Mutex::default(),
            runtime: Runtime::current(),
        };
        let ask = |ask: Value| {
            let answer = guard.answer(serde_json::from_value(ask).unwrap());
            answer.map_err(|e| serde_json::to_value(e).unwrap())
        };

        let desk = json!({"id": at(9), "address": "https://desk.example"});
        let (room, _): (Id, String) =
            serde_json::from_value(ask(json!({"create_room_key": desk.clone()})).unwrap()).unwrap();
        assert_eq!(ask(json!({"has_room_key": room})).unwrap(), true);
        let given = ask(json!("load")).unwrap();
        let fields: Vec<_> = given.as_object().unwrap().keys().cloned().collect();
        assert_eq!(fields, ["device", "rooms", "settings"]);

        // An owner key signs nothing but what an administrator asked for, and this device as an owner.
        let (owner, _): (Id, String) = serde_json::from_value(
            ask(json!({"create_owner_key": {"desk": desk.clone(), "setup": at(8)}})).unwrap(),
        )
        .unwrap();
        let not_allowed = json!({"store": {"refused": "not_allowed"}});
        let registry =
            |change: Value| json!({"sign_registry": {"desk": at(9), "change": change, "on_top_of": null}});
        ask(registry(json!("join"))).unwrap();
        for wrong in [json!(ban(1)), json!({"invites_let_in": false})] {
            assert_eq!(ask(registry(wrong)).unwrap_err(), not_allowed);
        }
        guard.grants.reader(false)(line(1).as_bytes());
        assert!(ask(registry(json!(ban(1)))).is_err());
        guard.grants.reader(true)(line(1).as_bytes());
        ask(registry(json!(ban(1)))).unwrap();
        assert!(ask(registry(json!(ban(2)))).is_err());
        let content = r#"{"format":3,"version":9,"owners":[],"creators":[],"no_creators":[],"banned":[]}"#;
        for key in [owner, room] {
            let sign = json!({"sign": {"room": key, "kind": "registry", "payload": content}});
            assert!(ask(sign).is_err());
        }
        // Nor can another key take its place.
        assert!(ask(json!({"create_owner_key": {"desk": desk.clone(), "setup": at(8)}})).is_err());
        let again = json!({"backup_again": {"desk": desk, "setup": vec![8; 32]}});
        assert_eq!(ask(again).unwrap(), Value::Null);
        let other = vec![1; 32];
        assert!(ask(json!({"restore_owner_key": {"desk": at(9), "key": other}})).is_err());
        let pass = |days: u64, uses: u64| {
            let expires = alan_net::util::unix_now() + days * 24 * 3600;
            let terms = json!({"pass": at(1), "uses": uses, "expires": expires, "create": true});
            ask(json!({"sign_pass": {"desk": at(9), "terms": terms}}))
        };
        assert!(pass(31, 1).is_err() && pass(1, 51).is_err() && pass(1, 0).is_err());
        assert_eq!((0..100).filter(|_| pass(30, 50).is_ok()).count(), 20);

        let open = |ip: &str| ask(json!({"open_adapter": ip})).unwrap_err().to_string();
        for ip in [
            "192.168.1.1",
            "10.213.0.53",
            "127.0.0.1",
            "10.213.4.255",
            "10.213.4.4",
        ] {
            assert!(open(ip).contains(ip), "{}", open(ip));
        }
        // Only the one that follows from the device's key gets further.
        let device: Saved = serde_json::from_value(given).unwrap();
        let ours = home(&alan_core::Secret::from_bytes(&device.device).id());
        assert!(open(&ours.to_string()).contains("nobody is there"));
        let smb = json!({"hosted": [{"proto": "tcp", "port": 445}], "relay": null});
        assert!(ask(json!({"set_firewall": smb})).is_err());

        // The authority of this PC says nothing about the names of others.
        let key = alan_pki::SiteKey::new().unwrap().public();
        let certify = |name: &str| ask(json!({"certify": {"key": key, "names": [name]}}));
        assert_eq!(
            certify("shop.treehouse.alan").unwrap().as_array().unwrap().len(),
            2
        );
        assert!(certify("example.com").is_err() && certify("*.alan").is_err());
    }

    #[test]
    fn dangerous_ports_are_refused_here_too() {
        let ports = |all: &[Port]| all.iter().copied().collect();
        assert!(check_ports(&ports(&[Port::Tcp(80), Port::Udp(4000), Port::Ping]), Some(3340)).is_ok());
        for never in NEVER_OPEN.into_iter().chain([0]) {
            assert!(check_ports(&ports(&[Port::Tcp(never)]), None).is_err());
            assert!(check_ports(&ports(&[Port::Udp(never)]), None).is_err());
            assert!(check_ports(&ports(&[]), Some(never)).is_err());
        }
        let many = (1..=2000).map(|p| Port::Udp(10_000 + p)).collect();
        assert!(check_ports(&many, None).is_err());
    }

    #[test]
    fn nothing_else_can_be_asked() {
        for wrong in [
            json!("owner_key"),
            json!({"read_key": "owner"}),
            json!({"sign": {"room": "x", "kind": "room", "payload": ""}}),
            json!({"load": null, "also": 1}),
        ] {
            assert!(serde_json::from_value::<Ask>(wrong.clone()).is_err(), "{wrong}");
        }
    }
}
