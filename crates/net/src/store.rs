//! The files of a device: its settings and its keys.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use alan_core::{Id, Refused, Secret, desk::Desk, rooms::LanRoom, text};
use data_encoding::HEXLOWER;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoreError {
    /// The file exists, but is not what was written.
    Damaged(PathBuf),
    /// Another program uses this folder.
    InUse(PathBuf),
    Io(PathBuf, String),
    /// The keys are not for this.
    Refused(Refused),
    /// Whoever has the files and keys does not answer.
    Lost(String),
}

impl StoreError {
    pub fn io(path: &Path, e: io::Error) -> Self {
        StoreError::Io(path.into(), e.to_string())
    }
}

impl From<Refused> for StoreError {
    fn from(e: Refused) -> Self {
        StoreError::Refused(e)
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            StoreError::Damaged(path) => write!(f, "{} is damaged or missing", path.display()),
            StoreError::InUse(path) => write!(f, "{} is used by another Alan", path.display()),
            StoreError::Io(path, e) => write!(f, "{}: {e}", path.display()),
            StoreError::Refused(e) => e.fmt(f),
            StoreError::Lost(e) => write!(f, "the part of Alan that keeps the keys does not answer: {e}"),
        }
    }
}

impl std::error::Error for StoreError {}

pub(crate) type Result<T> = std::result::Result<T, StoreError>;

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
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(StoreError::io(&path, e)),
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
    /// Whether a front desk knew this device once. Then `rooms.json` must exist.
    #[serde(default)]
    pub registered: bool,
    /// The front desks that know this device.
    #[serde(default)]
    pub desks: Vec<Desk>,
    /// Those of them that this device owns.
    #[serde(default)]
    pub owned: BTreeSet<Id>,
    /// What their owners call them, from passes. Nothing proves it.
    #[serde(default)]
    pub desk_names: BTreeMap<Id, String>,
    /// For whom each pass is that was made here.
    #[serde(default)]
    pub notes: BTreeMap<Id, Note>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub desk: Id,
    pub text: String,
    /// When the pass ends.
    pub expires: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayHost {
    pub on: bool,
    pub url: String,
}

pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let Some(bytes) = read(path)? else {
        return Ok(None);
    };
    let value = serde_json::from_slice(&bytes);
    value.map(Some).map_err(|_| StoreError::Damaged(path.into()))
}

fn parse_key(text: &[u8]) -> Option<Secret> {
    let key = HEXLOWER.decode(text.trim_ascii()).ok()?;
    <[u8; 32]>::try_from(key).ok().map(|key| Secret::from_bytes(&key))
}

pub(crate) fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(StoreError::io(path, e)),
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
    write().map_err(|e| StoreError::io(path, e))
}

pub(crate) fn name_of_this_computer() -> String {
    let name = std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| fs::read_to_string("/etc/hostname").ok());
    name.and_then(|n| text::clean_display_name(&n))
        .unwrap_or_else(|| "friend".into())
}
