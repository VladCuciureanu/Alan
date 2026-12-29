//! What a device keeps on disk: its key, the keys of its own rooms, its rooms, and its settings.
//!
//! A damaged file is reported and left alone. A new identity or an empty state in its place would let removed
//! members back in and lose the user's rooms.

use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use alan_core::{Id, Secret, rooms::LanRoom, text};
use data_encoding::HEXLOWER;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::util::new_secret;

const DEVICE: &str = "device";
const ALAN: &str = "alan";

#[derive(Debug)]
pub enum StoreError {
    /// The file exists, but is not what was written.
    Damaged(PathBuf),
    /// Another program uses this folder.
    InUse(PathBuf),
    Io(PathBuf, io::Error),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            StoreError::Damaged(path) => write!(f, "{} is damaged or missing", path.display()),
            StoreError::InUse(path) => write!(f, "{} is used by another Alan", path.display()),
            StoreError::Io(path, e) => write!(f, "{}: {e}", path.display()),
        }
    }
}

impl std::error::Error for StoreError {}

type Result<T> = std::result::Result<T, StoreError>;

/// Where secret keys are kept. The Windows service encrypts them.
pub trait KeyStore: Send + Sync {
    fn read(&self, name: &str) -> Result<Option<Secret>>;
    fn write(&self, name: &str, key: &Secret) -> Result<()>;
    fn delete(&self, name: &str) -> Result<()>;
}

/// One file for each key, readable by its owner only.
pub struct KeyFiles(pub PathBuf);

impl KeyFiles {
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(format!("{name}.key"))
    }
}

impl KeyStore for KeyFiles {
    fn read(&self, name: &str) -> Result<Option<Secret>> {
        let path = self.path(name);
        let Some(text) = read(&path)? else {
            return Ok(None);
        };
        parse_key(&text).map(Some).ok_or(StoreError::Damaged(path))
    }

    fn write(&self, name: &str, key: &Secret) -> Result<()> {
        write_atomically(&self.path(name), HEXLOWER.encode(&key.to_bytes()).as_bytes())
    }

    fn delete(&self, name: &str) -> Result<()> {
        let path = self.path(name);
        match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(StoreError::Io(path, e)),
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub name: String,
    #[serde(default)]
    pub lan_room: LanRoom,
    #[serde(default)]
    pub find_lan_games: bool,
    #[serde(default)]
    pub relay_host: Option<RelayHost>,
    /// Joins rooms as a machine, not as somebody's PC.
    #[serde(default)]
    pub machine: bool,
    /// Whether `rooms.json` must exist.
    #[serde(default)]
    pub registered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayHost {
    pub on: bool,
    pub url: String,
}

pub struct Store {
    folder: PathBuf,
    keys: Arc<dyn KeyStore>,
    /// Locked for as long as this lives.
    _lock: File,
}

/// What `Store::open` found.
pub struct Loaded {
    pub store: Store,
    pub device: Secret,
    pub settings: Settings,
    /// For `Rooms::restore`; `None` before the first registration.
    pub rooms: Option<Vec<u8>>,
}

impl Store {
    pub fn open(folder: &Path, keys: Arc<dyn KeyStore>) -> Result<Loaded> {
        let io = |e| StoreError::Io(folder.into(), e);
        fs::create_dir_all(folder).map_err(io)?;
        let lock = File::create(folder.join("lock")).map_err(io)?;
        lock.try_lock().map_err(|_| StoreError::InUse(folder.into()))?;
        let store = Store {
            folder: folder.into(),
            keys,
            _lock: lock,
        };
        let settings: Option<Settings> = store.read_json(&store.settings_file())?;
        let rooms = read(&store.rooms_file())?;
        let device = store.keys.read(DEVICE)?;
        let used = rooms.is_some() || settings.as_ref().is_some_and(|s| s.registered);
        if used && device.is_none() {
            return Err(StoreError::Damaged(folder.join("device.key")));
        }
        if rooms.is_none() && used {
            return Err(StoreError::Damaged(store.rooms_file()));
        }
        let device = match device {
            Some(key) => key,
            None => {
                let key = new_secret();
                store.keys.write(DEVICE, &key)?;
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
            store,
            device,
            settings,
            rooms,
        })
    }

    pub fn rooms_file(&self) -> PathBuf {
        self.folder.join("rooms.json")
    }

    fn settings_file(&self) -> PathBuf {
        self.folder.join("settings.json")
    }

    fn read_json<T: DeserializeOwned>(&self, path: &Path) -> Result<Option<T>> {
        let Some(bytes) = read(path)? else {
            return Ok(None);
        };
        let value = serde_json::from_slice(&bytes);
        value.map(Some).map_err(|_| StoreError::Damaged(path.into()))
    }

    pub fn save_rooms(&self, rooms: &[u8]) -> Result<()> {
        write_atomically(&self.rooms_file(), rooms)
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        let json = serde_json::to_vec_pretty(settings).expect("only strings and flags");
        write_atomically(&self.settings_file(), &json)
    }

    pub fn alan_key(&self) -> Result<Option<Secret>> {
        self.keys.read(ALAN)
    }

    /// Never replaces one that exists.
    pub fn create_alan_key(&self) -> Result<Secret> {
        if let Some(key) = self.alan_key()? {
            return Ok(key);
        }
        let key = new_secret();
        self.keys.write(ALAN, &key)?;
        Ok(key)
    }

    pub fn room_key(&self, room: &Id) -> Result<Option<Secret>> {
        self.keys.read(&format!("room-{room}"))
    }

    pub fn save_room_key(&self, key: &Secret) -> Result<()> {
        self.keys.write(&format!("room-{}", key.id()), key)
    }

    pub fn delete_room_key(&self, room: &Id) -> Result<()> {
        self.keys.delete(&format!("room-{room}"))
    }
}

/// A new key in a file of its own, or the one that is there: nothing is ever overwritten.
pub fn create_key_file(path: &Path) -> Result<Secret> {
    let io = |e| StoreError::Io(path.into(), e);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = match options.open(path) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let key = parse_key(&fs::read(path).map_err(io)?);
            return key.ok_or(StoreError::Damaged(path.into()));
        }
        file => file.map_err(io)?,
    };
    let key = new_secret();
    let write = file.write_all(HEXLOWER.encode(&key.to_bytes()).as_bytes());
    write.and_then(|()| file.sync_all()).map_err(io)?;
    Ok(key)
}

fn parse_key(text: &[u8]) -> Option<Secret> {
    let key = HEXLOWER.decode(text.trim_ascii()).ok()?;
    <[u8; 32]>::try_from(key).ok().map(|key| Secret::from_bytes(&key))
}

fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(StoreError::Io(path.into(), e)),
    }
}

/// The file holds either the old content or the new one, also after a power cut.
pub fn write_atomically(path: &Path, content: &[u8]) -> Result<()> {
    let new = path.with_extension("new");
    let write = || {
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&new)?;
        file.write_all(content)?;
        file.sync_all()?;
        fs::rename(&new, path)
    };
    write().map_err(|e| StoreError::Io(path.into(), e))
}

fn name_of_this_computer() -> String {
    let name = std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| fs::read_to_string("/etc/hostname").ok());
    name.and_then(|n| text::clean_display_name(&n))
        .unwrap_or_else(|| "friend".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(folder: &Path) -> Result<Loaded> {
        Store::open(folder, Arc::new(KeyFiles(folder.into())))
    }

    fn is_damaged(result: Result<Loaded>) -> bool {
        matches!(result, Err(StoreError::Damaged(_)))
    }

    #[test]
    fn a_device_keeps_its_identity_and_settings() {
        let dir = tempfile::tempdir().unwrap();
        let first = open(dir.path()).unwrap();
        let id = first.device.id();
        let mut settings = first.settings.clone();
        settings.name = "Zoë".into();
        first.store.save_settings(&settings).unwrap();
        assert!(matches!(open(dir.path()), Err(StoreError::InUse(_))));
        drop(first);
        let second = open(dir.path()).unwrap();
        assert_eq!((second.device.id(), second.settings), (id, settings));
    }

    #[test]
    fn what_is_damaged_is_reported_and_kept() {
        for file in ["device.key", "settings.json"] {
            let dir = tempfile::tempdir().unwrap();
            drop(open(dir.path()).unwrap());
            fs::write(dir.path().join(file), "{").unwrap();
            assert!(is_damaged(open(dir.path())), "{file}");
            assert_eq!(fs::read(dir.path().join(file)).unwrap(), b"{", "{file}");
        }
    }

    #[test]
    fn what_is_missing_is_not_replaced_once_it_was_used() {
        for gone in ["device.key", "rooms.json"] {
            let dir = tempfile::tempdir().unwrap();
            let mut first = open(dir.path()).unwrap();
            first.settings.registered = true;
            first.store.save_settings(&first.settings).unwrap();
            first.store.save_rooms(b"{}").unwrap();
            drop(first);
            fs::remove_file(dir.path().join(gone)).unwrap();
            assert!(is_damaged(open(dir.path())), "{gone}");
            assert!(!dir.path().join(gone).exists());
        }
    }

    #[test]
    fn a_key_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("address.key");
        let made = create_key_file(&path).unwrap();
        assert_eq!(fs::read(&path).unwrap().len(), 64);
        assert_eq!(create_key_file(&path).unwrap().id(), made.id());
        fs::write(&path, "something else").unwrap();
        assert!(matches!(create_key_file(&path), Err(StoreError::Damaged(_))));
        assert_eq!(fs::read(&path).unwrap(), b"something else");
    }

    #[test]
    fn keys_of_rooms_come_and_go() {
        let dir = tempfile::tempdir().unwrap();
        let store = open(dir.path()).unwrap().store;
        let key = new_secret();
        assert!(store.room_key(&key.id()).unwrap().is_none());
        store.save_room_key(&key).unwrap();
        assert_eq!(store.room_key(&key.id()).unwrap().unwrap().id(), key.id());
        store.delete_room_key(&key.id()).unwrap();
        assert!(store.room_key(&key.id()).unwrap().is_none());

        let alan = store.create_alan_key().unwrap().id();
        assert_eq!(store.create_alan_key().unwrap().id(), alan);
    }
}
