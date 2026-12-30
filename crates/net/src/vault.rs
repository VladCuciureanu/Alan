//! What a device keeps on disk, and the keys that never leave it. The network's part of Alan asks a `Vault` for what it
//! needs; on Windows that is in another process, which has the rights that this one lacks.
//!
//! A damaged file is reported and left alone. A new identity or an empty state in its place would let removed
//! members back in and lose the user's rooms.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use alan_core::{
    Id, Refused, Secret, Signer,
    code::encode_backup,
    documents::{Registry, ShortName},
    envelope::{Envelope, Signed, check_for_room},
    rooms::LanRoom,
};
use serde::{Deserialize, Serialize};
use tracing::error;

use crate::{
    store::{
        KeyStore, Result, Settings, StoreError, name_of_this_computer, read, read_json, write_atomically,
    },
    util::{lock, new_secret},
};

const DEVICE: &str = "device";
const ALAN: &str = "alan";

/// None of the calls waits for anything but the disk, or the process that has it.
pub trait Vault: Send + Sync {
    /// Makes the device's key at the first call.
    fn load(&self) -> Result<Loaded>;
    fn save_rooms(&self, rooms: &[u8]) -> Result<()>;
    fn save_settings(&self, settings: &Settings) -> Result<()>;

    fn has_alan_key(&self) -> Result<bool>;
    fn has_room_key(&self, room: &Id) -> Result<bool>;
    /// The new room's id, and the backup code of its key, which is shown once.
    fn create_room_key(&self) -> Result<(Id, String)>;
    fn delete_room_key(&self, room: &Id) -> Result<()>;

    /// Signs a correct document of the room `key`, with that room's key, and nothing else.
    fn sign(&self, key: &Id, kind: &str, payload: &[u8]) -> Result<[u8; 64]>;
    /// Signs the next registry with the Alan key: `on_top_of` with one change.
    fn sign_registry(&self, change: &RegistryChange, on_top_of: Option<&Envelope>) -> Result<Envelope>;
}

pub struct Loaded {
    pub device: Secret,
    pub settings: Settings,
    /// For `Rooms::restore`; `None` before the first registration.
    pub rooms: Option<Vec<u8>>,
}

/// What an admin of Alan can change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum RegistryChange {
    Creator { device: Id, allowed: bool },
    Ban { device: Id, banned: bool },
    Name { name: String, to: Option<ShortName> },
}

impl RegistryChange {
    fn apply(&self, registry: &mut Registry) {
        let set = |ids: &mut Vec<Id>, id: &Id, present: bool| {
            ids.retain(|i| i != id);
            if present {
                ids.push(*id);
            }
        };
        match self {
            RegistryChange::Creator { device, allowed } => set(&mut registry.creators, device, *allowed),
            RegistryChange::Ban { device, banned } => set(&mut registry.banned, device, *banned),
            RegistryChange::Name { name, to: Some(to) } => {
                registry.names.insert(name.clone(), *to);
            }
            RegistryChange::Name { name, to: None } => {
                registry.names.remove(name);
            }
        }
    }
}

/// The key of a room that is in a vault.
pub struct RoomKey {
    pub vault: Arc<dyn Vault>,
    pub room: Id,
}

impl Signer for RoomKey {
    fn id(&self) -> Id {
        self.room
    }

    fn sign_document(&self, kind: &str, payload: &[u8]) -> alan_core::Result<[u8; 64]> {
        self.vault.sign(&self.room, kind, payload).map_err(|e| match e {
            StoreError::Refused(e) => e,
            e => {
                error!("cannot use the key of the room: {e}");
                Refused::NoKey
            }
        })
    }
}

/// A folder that this process can use itself.
pub struct LocalVault {
    folder: PathBuf,
    keys: Arc<dyn KeyStore>,
    /// The highest version of a registry that was signed here.
    signed: Mutex<u64>,
    /// Locked for as long as this lives.
    _lock: File,
}

impl LocalVault {
    /// Fails if another program uses the folder.
    pub fn open(folder: &Path, keys: Arc<dyn KeyStore>) -> Result<Self> {
        let io = |e| StoreError::io(folder, e);
        fs::create_dir_all(folder).map_err(io)?;
        let lock = File::create(folder.join("lock")).map_err(io)?;
        lock.try_lock().map_err(|_| StoreError::InUse(folder.into()))?;
        Ok(LocalVault {
            folder: folder.into(),
            keys,
            signed: Mutex::default(),
            _lock: lock,
        })
    }

    fn rooms_file(&self) -> PathBuf {
        self.folder.join("rooms.json")
    }

    fn settings_file(&self) -> PathBuf {
        self.folder.join("settings.json")
    }

    /// The public Alan key, if the secret one is here.
    pub fn alan_id(&self) -> Result<Option<Id>> {
        Ok(self.keys.read(ALAN)?.map(|key| key.id()))
    }

    /// Never replaces one that exists.
    pub fn create_alan_key(&self) -> Result<Id> {
        if let Some(id) = self.alan_id()? {
            return Ok(id);
        }
        let key = new_secret();
        self.keys.write(ALAN, &key)?;
        Ok(key.id())
    }
}

/// The name under which the key of a room is kept.
pub fn name_of_room_key(room: &Id) -> String {
    format!("room-{room}")
}

impl Vault for LocalVault {
    fn load(&self) -> Result<Loaded> {
        let settings: Option<Settings> = read_json(&self.settings_file())?;
        let rooms = read(&self.rooms_file())?;
        let device = self.keys.read(DEVICE)?;
        let used = rooms.is_some() || settings.as_ref().is_some_and(|s| s.registered);
        if used && device.is_none() {
            return Err(StoreError::Damaged(self.folder.join("device.key")));
        }
        if rooms.is_none() && used {
            return Err(StoreError::Damaged(self.rooms_file()));
        }
        let device = match device {
            Some(key) => key,
            None => {
                let key = new_secret();
                self.keys.write(DEVICE, &key)?;
                key
            }
        };
        let settings = settings.unwrap_or_else(|| Settings {
            name: name_of_this_computer(),
            lan_room: LanRoom::Automatic,
            find_lan_games: false,
            relay_host: None,
            machine: false,
            registered: rooms.is_some(),
        });
        Ok(Loaded {
            device,
            settings,
            rooms,
        })
    }

    fn save_rooms(&self, rooms: &[u8]) -> Result<()> {
        write_atomically(&self.rooms_file(), rooms)
    }

    fn save_settings(&self, settings: &Settings) -> Result<()> {
        let json = serde_json::to_vec_pretty(settings).expect("only strings and flags");
        write_atomically(&self.settings_file(), &json)
    }

    fn has_alan_key(&self) -> Result<bool> {
        Ok(self.alan_id()?.is_some())
    }

    fn has_room_key(&self, room: &Id) -> Result<bool> {
        Ok(self.keys.read(&name_of_room_key(room))?.is_some())
    }

    fn create_room_key(&self) -> Result<(Id, String)> {
        let key = new_secret();
        self.keys.write(&name_of_room_key(&key.id()), &key)?;
        Ok((key.id(), encode_backup(&key)))
    }

    fn delete_room_key(&self, room: &Id) -> Result<()> {
        self.keys.delete(&name_of_room_key(room))
    }

    fn sign(&self, key: &Id, kind: &str, payload: &[u8]) -> Result<[u8; 64]> {
        check_for_room(key, kind, payload)?;
        let secret = self.keys.read(&name_of_room_key(key))?;
        let secret = secret.filter(|s| s.id() == *key).ok_or(Refused::NotAllowed)?;
        Ok(secret.sign_document(kind, payload)?)
    }

    fn sign_registry(&self, change: &RegistryChange, on_top_of: Option<&Envelope>) -> Result<Envelope> {
        let alan = self.keys.read(ALAN)?.ok_or(Refused::NotAllowed)?;
        let mut registry = match on_top_of {
            Some(known) => {
                let known = known.open_as::<Registry>()?;
                if *known.by() != alan.id() {
                    return Err(Refused::WrongSigner.into());
                }
                known.content().clone()
            }
            None => Registry {
                version: 0,
                creators: vec![],
                banned: vec![],
                names: BTreeMap::new(),
            },
        };
        change.apply(&mut registry);
        registry.version += 1;
        // An old registry with one change would undo everything since. The same version again is all right: the last one
        // may not have reached the control service.
        let mut signed = lock(&self.signed);
        if registry.version < *signed {
            return Err(Refused::Older.into());
        }
        let version = registry.version;
        let envelope = Signed::new(registry, &alan)?.into_envelope();
        *signed = version;
        Ok(envelope)
    }
}

#[cfg(test)]
mod tests {
    use alan_core::documents::{Invite, RoomDoc};
    use serde_json::json;

    use super::*;
    use crate::store::KeyFiles;

    fn open(folder: &Path) -> Result<LocalVault> {
        LocalVault::open(folder, Arc::new(KeyFiles(folder.into())))
    }

    fn load(folder: &Path) -> Result<Loaded> {
        open(folder)?.load()
    }

    fn is_damaged(result: Result<Loaded>) -> bool {
        matches!(result, Err(StoreError::Damaged(_)))
    }

    #[test]
    fn a_device_keeps_its_identity_and_settings() {
        let dir = tempfile::tempdir().unwrap();
        let vault = open(dir.path()).unwrap();
        let first = vault.load().unwrap();
        let id = first.device.id();
        let mut settings = first.settings.clone();
        settings.name = "Zoë".into();
        vault.save_settings(&settings).unwrap();
        assert!(matches!(open(dir.path()), Err(StoreError::InUse(_))));
        drop(vault);
        let second = load(dir.path()).unwrap();
        assert_eq!((second.device.id(), second.settings), (id, settings));
    }

    #[test]
    fn what_is_damaged_is_reported_and_kept() {
        for file in ["device.key", "settings.json"] {
            let dir = tempfile::tempdir().unwrap();
            load(dir.path()).unwrap();
            fs::write(dir.path().join(file), "{").unwrap();
            assert!(is_damaged(load(dir.path())), "{file}");
            assert_eq!(fs::read(dir.path().join(file)).unwrap(), b"{", "{file}");
        }
    }

    #[test]
    fn what_is_missing_is_not_replaced_once_it_was_used() {
        for gone in ["device.key", "rooms.json"] {
            let dir = tempfile::tempdir().unwrap();
            let vault = open(dir.path()).unwrap();
            let mut settings = vault.load().unwrap().settings;
            settings.registered = true;
            vault.save_settings(&settings).unwrap();
            vault.save_rooms(b"{}").unwrap();
            drop(vault);
            fs::remove_file(dir.path().join(gone)).unwrap();
            assert!(is_damaged(load(dir.path())), "{gone}");
            assert!(!dir.path().join(gone).exists());
        }
    }

    #[test]
    fn keys_of_rooms_come_and_go() {
        let dir = tempfile::tempdir().unwrap();
        let vault = open(dir.path()).unwrap();
        let (room, backup) = vault.create_room_key().unwrap();
        assert_eq!(alan_core::code::parse_backup(&backup).unwrap().id(), room);
        assert!(vault.has_room_key(&room).unwrap());
        assert!(!vault.has_room_key(&new_secret().id()).unwrap());
        vault.delete_room_key(&room).unwrap();
        assert!(!vault.has_room_key(&room).unwrap());

        assert!(!vault.has_alan_key().unwrap());
        let alan = vault.create_alan_key().unwrap();
        assert_eq!(vault.create_alan_key().unwrap(), alan);
        assert!(vault.has_alan_key().unwrap());
    }

    fn payload(content: &impl Serialize) -> Vec<u8> {
        serde_json::to_vec(content).unwrap()
    }

    fn room_doc(room: Id) -> RoomDoc {
        RoomDoc {
            room,
            version: 1,
            created_by: Id::from_bytes([1; 32]),
        }
    }

    fn refusal<T>(result: Result<T>) -> Refused {
        match result {
            Err(StoreError::Refused(e)) => e,
            Err(e) => panic!("{e}"),
            Ok(_) => panic!("it was signed"),
        }
    }

    #[test]
    fn a_room_key_signs_as_if_it_were_here() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(open(dir.path()).unwrap());
        let (room, backup) = vault.create_room_key().unwrap();
        let secret = alan_core::code::parse_backup(&backup).unwrap();
        let key = RoomKey { vault, room };
        let far = Signed::new(room_doc(room), &key).unwrap();
        assert_eq!(far, Signed::new(room_doc(room), &secret).unwrap());
        assert!(far.envelope().open().is_ok());
    }

    #[test]
    fn a_room_key_signs_only_documents_of_its_room() {
        let dir = tempfile::tempdir().unwrap();
        let vault = open(dir.path()).unwrap();
        let (room, _) = vault.create_room_key().unwrap();
        let (other, _) = vault.create_room_key().unwrap();
        vault.create_alan_key().unwrap();
        let sign = |kind: &str, payload: &[u8]| vault.sign(&room, kind, payload);

        let invite = |room| {
            payload(&Invite {
                room,
                invite: Id::from_bytes([3; 32]),
                expires: 2_000_000_000,
                label: String::new(),
            })
        };
        assert!(sign("room", &payload(&room_doc(room))).is_ok());
        assert!(sign("invite", &invite(room)).is_ok());

        let refused = |kind: &str, payload: &[u8]| refusal(sign(kind, payload));
        assert_eq!(refused("room", &payload(&room_doc(other))), Refused::WrongSigner);
        assert_eq!(refused("invite", &invite(other)), Refused::WrongSigner);
        let registry = payload(&json!({"version": 1, "creators": [], "banned": [], "names": {}}));
        assert_eq!(refused("registry", &registry), Refused::WrongSigner);
        assert_eq!(refused("room", &registry), Refused::BadPayload);
        let join = payload(&json!({
            "room": room, "invite": room, "id": room, "name": "a", "ip": "10.213.1.1",
            "ip_sig": "00".repeat(64), "device_sig": "00".repeat(64),
        }));
        assert_eq!(refused("join", &join), Refused::WrongSigner);
        assert_eq!(refused("rules", &payload(&room_doc(room))), Refused::BadPayload);
        for nonsense in [&b""[..], b"null", b"{}", b"\xff"] {
            assert_eq!(refused("members", nonsense), Refused::BadPayload);
        }
        for kind in ["", "request", "room\0", "Room"] {
            assert_eq!(refused(kind, &payload(&room_doc(room))), Refused::UnknownType);
        }

        let absent = new_secret().id();
        let no_key = vault.sign(&absent, "room", &payload(&room_doc(absent)));
        assert_eq!(refusal(no_key), Refused::NotAllowed);
        // Not with the Alan key either.
        let alan = vault.alan_id().unwrap().unwrap();
        let with_alan = vault.sign(&alan, "room", &payload(&room_doc(alan)));
        assert_eq!(refusal(with_alan), Refused::NotAllowed);
    }

    #[test]
    fn a_registry_grows_by_one_change_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let vault = open(dir.path()).unwrap();
        let device = Id::from_bytes([7; 32]);
        let ban = |banned| RegistryChange::Ban { device, banned };
        assert_eq!(
            refusal(vault.sign_registry(&ban(true), None)),
            Refused::NotAllowed
        );
        vault.create_alan_key().unwrap();

        let content = |e: &Envelope| e.open_as::<Registry>().unwrap().content().clone();
        let first = vault.sign_registry(&ban(true), None).unwrap();
        assert_eq!(
            (content(&first).version, content(&first).banned),
            (1, vec![device])
        );
        let creator = RegistryChange::Creator {
            device,
            allowed: true,
        };
        let second = vault.sign_registry(&creator, Some(&first)).unwrap();
        assert_eq!(content(&second).version, 2);
        assert_eq!(content(&second).banned, [device]);
        assert_eq!(content(&second).creators, [device]);
        // Again, because the control service did not get it.
        assert!(vault.sign_registry(&creator, Some(&first)).is_ok());
        let third = vault.sign_registry(&ban(false), Some(&second)).unwrap();
        assert!(content(&third).banned.is_empty());

        // An old one would undo what came after it.
        assert_eq!(
            refusal(vault.sign_registry(&creator, Some(&first))),
            Refused::Older
        );
        assert_eq!(refusal(vault.sign_registry(&creator, None)), Refused::Older);

        let name = |name: &str| RegistryChange::Name {
            name: name.into(),
            to: Some(ShortName {
                id: device,
                room: device,
            }),
        };
        assert_eq!(
            refusal(vault.sign_registry(&name("a.b"), Some(&third))),
            Refused::BadName
        );
        let fourth = vault.sign_registry(&name("wiki"), Some(&third)).unwrap();
        assert!(content(&fourth).names.contains_key("wiki"));
    }

    #[test]
    fn a_registry_of_somebody_else_is_no_base() {
        let dir = tempfile::tempdir().unwrap();
        let vault = open(dir.path()).unwrap();
        vault.create_alan_key().unwrap();
        let registry = Registry {
            version: 5,
            creators: vec![],
            banned: vec![],
            names: BTreeMap::new(),
        };
        let forged = Signed::new(registry, &new_secret()).unwrap().into_envelope();
        let change = RegistryChange::Ban {
            device: Id::from_bytes([7; 32]),
            banned: true,
        };
        let sign = |base: &Envelope| refusal(vault.sign_registry(&change, Some(base)));
        assert_eq!(sign(&forged), Refused::WrongSigner);
        let altered = Envelope {
            by: vault.alan_id().unwrap().unwrap().to_string(),
            ..forged
        };
        assert_eq!(sign(&altered), Refused::BadSignature);
    }

    #[test]
    fn errors_and_changes_survive_a_pipe() {
        for error in [
            StoreError::Damaged("a".into()),
            StoreError::Io("a".into(), "b".into()),
            StoreError::Refused(Refused::Older),
            StoreError::Lost("gone".into()),
        ] {
            let json = serde_json::to_string(&error).unwrap();
            assert_eq!(serde_json::from_str::<StoreError>(&json).unwrap(), error);
        }
        let change = RegistryChange::Name {
            name: "wiki".into(),
            to: None,
        };
        let json = serde_json::to_string(&change).unwrap();
        assert_eq!(serde_json::from_str::<RegistryChange>(&json).unwrap(), change);
    }
}
