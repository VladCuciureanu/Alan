//! What a device keeps on disk, and the keys that never leave it. The network's part of Alan asks a `Vault` for what it
//! needs; on Windows that is in another process, which has the rights that this one lacks.
//!
//! A damaged file is reported and left alone. A new identity or an empty state in its place would let removed
//! members back in and lose the user's rooms.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use alan_core::{
    Id, Refused, Secret, Signer,
    code::Code,
    desk::{Desk, owner_proof},
    documents::{FORMAT, More, Pass, Registry},
    envelope::{Envelope, Signed, check_for_room},
    rooms::LanRoom,
};
use serde::{Deserialize, Serialize};
use tracing::{error, info};

use crate::{
    store::{
        KeyStore, Result, Settings, StoreError, name_of_this_computer, read, read_json, write_atomically,
    },
    util::{lock, new_secret, unix_now},
};

pub const DEVICE: &str = "device";
/// Of all front desks together, so that whoever takes over the network's part of Alan cannot let in everybody.
const PASSES_PER_HOUR: usize = 20;
const HOUR: Duration = Duration::from_secs(3600);
const LONGEST_PASS: u64 = 30 * 24 * 3600;
/// For so long, a setup link shows the backup code again that the user has not kept.
const BACKUP_AGAIN: u64 = 24 * 3600;

/// None of the calls waits for anything but the disk, or the process that has it.
pub trait Vault: Send + Sync {
    /// Makes the device's key at the first call.
    fn load(&self) -> Result<Loaded>;
    fn save_rooms(&self, rooms: &[u8]) -> Result<()>;
    fn save_settings(&self, settings: &Settings) -> Result<()>;

    fn has_room_key(&self, room: &Id) -> Result<bool>;
    /// The new room's id, and the backup code of its key, which is shown once and names the front desk of the room.
    fn create_room_key(&self, desk: &Desk) -> Result<(Id, String)>;
    /// The key of a room from its backup code.
    fn restore_room_key(&self, key: &Secret) -> Result<()>;
    fn delete_room_key(&self, room: &Id) -> Result<()>;

    fn has_owner_key(&self, desk: &Id) -> Result<bool>;
    /// The public half, and the backup code. Never replaces a key. `setup`: the public half of the setup link's key.
    fn create_owner_key(&self, desk: &Desk, setup: &Id) -> Result<(Id, String)>;
    /// The backup code of a new owner key again, for whoever has the setup link that it was made with. `None` once the
    /// user has kept it, or a day later: from then on nobody gets it out of here.
    fn backup_again(&self, desk: &Desk, setup: &Secret) -> Result<Option<String>>;
    /// The user has kept the backup code.
    fn backup_kept(&self, desk: &Id) -> Result<()>;
    /// The owner key from its backup code. False if it is here already. Never replaces another one.
    fn restore_owner_key(&self, desk: &Id, key: &Secret) -> Result<bool>;
    fn delete_owner_key(&self, desk: &Id) -> Result<()>;
    /// Shows this front desk that this device, and no other, acts for its owner.
    fn owner_proof(&self, desk: &Id) -> Result<String>;

    /// Signs a correct document of the room `key`, with that room's key, and nothing else.
    fn sign(&self, key: &Id, kind: &str, payload: &[u8]) -> Result<[u8; 64]>;
    /// Signs the next registry of a front desk with its owner key: `on_top_of` with one change.
    fn sign_registry(
        &self,
        desk: &Id,
        change: &RegistryChange,
        on_top_of: Option<&Envelope>,
    ) -> Result<Envelope>;
    fn sign_pass(&self, desk: &Id, terms: &Terms) -> Result<Envelope>;
}

pub struct Loaded {
    pub device: Secret,
    pub settings: Settings,
    /// For `Rooms::restore`; `None` at first.
    pub rooms: Option<Vec<u8>>,
}

/// What the owner of a front desk can change there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum RegistryChange {
    /// Adds this device itself. It has the key already, so nobody has to ask an administrator for this.
    Join,
    Creator {
        device: Id,
        allowed: bool,
    },
    Ban {
        device: Id,
        banned: bool,
    },
    InvitesLetIn(bool),
}

/// What a pass is good for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Terms {
    /// The public half of its key.
    pub pass: Id,
    pub uses: u64,
    pub expires: u64,
    pub create: bool,
}

impl RegistryChange {
    /// Whether it would change nothing. Such a one is never signed: with enough of them, an old registry could be
    /// brought above the newest version.
    pub fn is_done(&self, registry: &Registry, me: &Id) -> bool {
        match self {
            RegistryChange::Join => registry.owners.contains(me),
            RegistryChange::Creator { device, allowed } => {
                registry.creators.contains(device) == *allowed
                    && registry.no_creators.contains(device) != *allowed
            }
            RegistryChange::Ban { device, banned } => registry.banned.contains(device) == *banned,
            RegistryChange::InvitesLetIn(yes) => registry.invites_let_in == Some(*yes),
        }
    }

    fn apply(&self, registry: &mut Registry, me: Id) {
        let set = |ids: &mut Vec<Id>, id: &Id, present: bool| {
            ids.retain(|i| i != id);
            if present {
                ids.push(*id);
            }
        };
        match self {
            RegistryChange::Join => set(&mut registry.owners, &me, true),
            RegistryChange::Creator { device, allowed } => {
                set(&mut registry.creators, device, *allowed);
                // Else a pass would still allow it.
                set(&mut registry.no_creators, device, !allowed);
            }
            RegistryChange::Ban { device, banned } => set(&mut registry.banned, device, *banned),
            RegistryChange::InvitesLetIn(yes) => registry.invites_let_in = Some(*yes),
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
    /// Held while a registry is signed, see `signed_file`.
    signing: Mutex<()>,
    /// When the last passes were signed.
    passes: Mutex<VecDeque<Instant>>,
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
            signing: Mutex::default(),
            passes: Mutex::default(),
            _lock: lock,
        })
    }

    fn rooms_file(&self) -> PathBuf {
        self.folder.join("rooms.json")
    }

    fn settings_file(&self) -> PathBuf {
        self.folder.join("settings.json")
    }

    /// The highest version of each front desk's registry that was signed here. It outlives the service and even the key,
    /// so that nobody can have an old registry signed again as the newest.
    fn signed_file(&self) -> PathBuf {
        self.folder.join("signed.json")
    }

    fn new_owner_file(&self, desk: &Id) -> PathBuf {
        self.folder.join(format!("new-owner-{desk}.json"))
    }

    fn me(&self) -> Result<Id> {
        let key = self.keys.read(DEVICE)?;
        Ok(key
            .ok_or(StoreError::Damaged(self.folder.join("device.key")))?
            .id())
    }

    fn owner_key(&self, desk: &Id) -> Result<Secret> {
        Ok(self
            .keys
            .read(&name_of_owner_key(desk))?
            .ok_or(Refused::NotAllowed)?)
    }
}

/// Beside an owner key whose backup code the user has not kept yet.
#[derive(Serialize, Deserialize)]
struct NewOwner {
    /// The public half of the setup link's key.
    setup: Id,
    made: u64,
}

/// The first Alan knew one front desk only, whose keys stood in the file with the rooms. Its rooms had open names and
/// cannot be used any more, so everybody makes new ones.
fn is_of_first_alan(rooms: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct First {
        #[serde(rename = "keys")]
        _keys: Keys,
        #[serde(rename = "rooms")]
        _rooms: Vec<serde_json::Value>,
    }
    #[derive(Deserialize)]
    struct Keys {
        #[serde(rename = "alan")]
        _alan: Id,
        #[serde(rename = "address")]
        _address: Id,
    }
    serde_json::from_slice::<First>(rooms).is_ok()
}

/// The name under which the key of a room is kept.
pub fn name_of_room_key(room: &Id) -> String {
    format!("room-{room}")
}

/// The name under which the owner key of a front desk is kept.
pub fn name_of_owner_key(desk: &Id) -> String {
    format!("owner-{desk}")
}

impl Vault for LocalVault {
    fn load(&self) -> Result<Loaded> {
        let mut settings: Option<Settings> = read_json(&self.settings_file())?;
        let mut rooms = read(&self.rooms_file())?;
        if rooms.as_deref().is_some_and(is_of_first_alan) {
            info!("the rooms are of the first Alan, which had other ones: they are put aside");
            if let Some(settings) = &mut settings {
                settings.registered = false;
                self.save_settings(settings)?;
            }
            let (from, to) = (self.rooms_file(), self.folder.join("rooms-of-first-alan.json"));
            fs::rename(&from, to).map_err(|e| StoreError::io(&from, e))?;
            rooms = None;
        }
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
            desks: Vec::new(),
            owned: BTreeSet::new(),
            desk_names: BTreeMap::new(),
            notes: BTreeMap::new(),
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

    fn has_room_key(&self, room: &Id) -> Result<bool> {
        Ok(self.keys.read(&name_of_room_key(room))?.is_some())
    }

    fn create_room_key(&self, desk: &Desk) -> Result<(Id, String)> {
        let key = new_secret();
        self.keys.write(&name_of_room_key(&key.id()), &key)?;
        let (id, desk) = (key.id(), desk.clone());
        Ok((id, Code::RoomBackup { key, desk }.encode()))
    }

    fn restore_room_key(&self, key: &Secret) -> Result<()> {
        self.keys.write(&name_of_room_key(&key.id()), key)
    }

    fn delete_room_key(&self, room: &Id) -> Result<()> {
        self.keys.delete(&name_of_room_key(room))
    }

    fn has_owner_key(&self, desk: &Id) -> Result<bool> {
        Ok(self.keys.read(&name_of_owner_key(desk))?.is_some())
    }

    fn create_owner_key(&self, desk: &Desk, setup: &Id) -> Result<(Id, String)> {
        if self.has_owner_key(&desk.id)? {
            return Err(Refused::Conflict.into());
        }
        let (setup, made) = (*setup, unix_now());
        let new = serde_json::to_vec(&NewOwner { setup, made }).expect("only an id and a number");
        write_atomically(&self.new_owner_file(&desk.id), &new)?;
        let key = new_secret();
        self.keys.write(&name_of_owner_key(&desk.id), &key)?;
        let (id, desk) = (key.id(), desk.clone());
        Ok((id, Code::OwnerBackup { key, desk }.encode()))
    }

    fn backup_again(&self, desk: &Desk, setup: &Secret) -> Result<Option<String>> {
        let new: Option<NewOwner> = read_json(&self.new_owner_file(&desk.id))?;
        let is_it = |n: NewOwner| n.setup == setup.id() && unix_now().abs_diff(n.made) < BACKUP_AGAIN;
        if !new.is_some_and(is_it) {
            return Ok(None);
        }
        let key = self.keys.read(&name_of_owner_key(&desk.id))?;
        let desk = desk.clone();
        Ok(key.map(|key| Code::OwnerBackup { key, desk }.encode()))
    }

    fn backup_kept(&self, desk: &Id) -> Result<()> {
        let file = self.new_owner_file(desk);
        match fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(StoreError::io(&file, e)),
            _ => Ok(()),
        }
    }

    fn restore_owner_key(&self, desk: &Id, key: &Secret) -> Result<bool> {
        let name = name_of_owner_key(desk);
        match self.keys.read(&name)? {
            Some(known) if known.id() == key.id() => Ok(false),
            Some(_) => Err(Refused::Conflict.into()),
            None => self.keys.write(&name, key).map(|()| true),
        }
    }

    fn delete_owner_key(&self, desk: &Id) -> Result<()> {
        self.backup_kept(desk)?;
        self.keys.delete(&name_of_owner_key(desk))
    }

    fn owner_proof(&self, desk: &Id) -> Result<String> {
        Ok(owner_proof(&self.owner_key(desk)?, desk, &self.me()?))
    }

    fn sign(&self, key: &Id, kind: &str, payload: &[u8]) -> Result<[u8; 64]> {
        check_for_room(key, kind, payload)?;
        let secret = self.keys.read(&name_of_room_key(key))?;
        let secret = secret.filter(|s| s.id() == *key).ok_or(Refused::NotAllowed)?;
        Ok(secret.sign_document(kind, payload)?)
    }

    fn sign_registry(
        &self,
        desk: &Id,
        change: &RegistryChange,
        on_top_of: Option<&Envelope>,
    ) -> Result<Envelope> {
        let owner = self.owner_key(desk)?;
        let mut registry = match on_top_of {
            Some(known) => {
                let known = known.open_as::<Registry>()?;
                if *known.by() != owner.id() {
                    return Err(Refused::WrongSigner.into());
                }
                known.content().clone()
            }
            None => Registry {
                format: FORMAT,
                version: 0,
                owners: vec![],
                creators: vec![],
                no_creators: vec![],
                banned: vec![],
                invites_let_in: None,
                more: More::new(),
            },
        };
        let me = self.me()?;
        if change.is_done(&registry, &me) {
            return Err(Refused::Conflict.into());
        }
        change.apply(&mut registry, me);
        registry.version += 1;
        // An old registry with one change would undo everything since. The same version again is all right: the last one
        // may not have reached the front desk.
        let _one = lock(&self.signing);
        let mut signed: BTreeMap<Id, u64> = read_json(&self.signed_file())?.unwrap_or_default();
        let highest = signed.entry(*desk).or_default();
        if registry.version < *highest {
            return Err(Refused::Older.into());
        }
        let version = registry.version;
        let envelope = Signed::new(registry, &owner)?.into_envelope();
        if *highest != version {
            *highest = version;
            let signed = serde_json::to_vec(&signed).expect("only ids and numbers");
            write_atomically(&self.signed_file(), &signed)?;
        }
        Ok(envelope)
    }

    fn sign_pass(&self, desk: &Id, terms: &Terms) -> Result<Envelope> {
        let owner = self.owner_key(desk)?;
        let now = unix_now();
        if terms.expires <= now {
            return Err(Refused::Expired.into());
        }
        if terms.expires > now + LONGEST_PASS {
            return Err(Refused::TooFarAhead.into());
        }
        let mut signed = lock(&self.passes);
        signed.retain(|at| at.elapsed() < HOUR);
        if signed.len() >= PASSES_PER_HOUR {
            return Err(Refused::Limit.into());
        }
        let pass = Pass {
            format: FORMAT,
            pass: terms.pass,
            uses: terms.uses,
            expires: terms.expires,
            create: terms.create,
            more: More::new(),
        };
        let envelope = Signed::new(pass, &owner)?.into_envelope();
        signed.push_back(Instant::now());
        Ok(envelope)
    }
}

#[cfg(test)]
mod tests {
    use alan_core::documents::{MAX_USES, RoomDoc};
    use serde_json::json;

    use super::*;
    use crate::store::KeyFiles;

    fn open(folder: &Path) -> Result<LocalVault> {
        LocalVault::open(folder, Arc::new(KeyFiles(folder.into())))
    }

    fn desk() -> Desk {
        Desk {
            id: Id::from_bytes([9; 32]),
            address: "https://desk.example".into(),
        }
    }

    fn load(folder: &Path) -> Result<Loaded> {
        open(folder)?.load()
    }

    /// The key that is in a backup code, and of which front desk.
    fn read_backup(code: &str) -> (Secret, Desk) {
        match Code::parse(code).unwrap() {
            Code::RoomBackup { key, desk } | Code::OwnerBackup { key, desk } => (key, desk),
            other => panic!("{other:?}"),
        }
    }

    /// One that owns a front desk, whose id and key come with it.
    fn owner(folder: &Path) -> (LocalVault, Id, Secret) {
        let vault = open(folder).unwrap();
        vault.load().unwrap();
        let (_, backup) = vault.create_owner_key(&desk(), &new_secret().id()).unwrap();
        (vault, desk().id, read_backup(&backup).0)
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
        let (room, backup) = vault.create_room_key(&desk()).unwrap();
        let (key, of) = read_backup(&backup);
        assert_eq!((key.id(), of), (room, desk()));
        assert!(vault.has_room_key(&room).unwrap());
        assert!(!vault.has_room_key(&new_secret().id()).unwrap());
        vault.delete_room_key(&room).unwrap();
        assert!(!vault.has_room_key(&room).unwrap());
        vault.restore_room_key(&key).unwrap();
        assert!(vault.has_room_key(&room).unwrap());
    }

    #[test]
    fn rooms_of_the_first_alan_are_put_aside() {
        let dir = tempfile::tempdir().unwrap();
        let device = load(dir.path()).unwrap().device.id();
        let write = |name: &str, content: &serde_json::Value| {
            fs::write(dir.path().join(name), content.to_string()).unwrap();
        };
        let keys = json!({"alan": "01".repeat(32), "address": "02".repeat(32)});
        let rooms = json!({"keys": keys, "me": device, "registry": null, "rooms": [{"id": "x"}], "left": []});
        write("rooms.json", &rooms);
        write(
            "settings.json",
            &json!({"name": "Ana", "find_lan_games": true, "registered": true}),
        );
        for _ in 0..2 {
            let loaded = load(dir.path()).unwrap();
            assert!(loaded.rooms.is_none() && !loaded.settings.registered);
            assert_eq!((loaded.device.id(), &*loaded.settings.name), (device, "Ana"));
            assert!(loaded.settings.find_lan_games);
        }
        let aside = fs::read_to_string(dir.path().join("rooms-of-first-alan.json")).unwrap();
        assert_eq!(aside, rooms.to_string());
        // What is only damaged is not taken for one.
        for damaged in ["", "{", "{\"rooms\": []}", "{\"keys\": {}, \"rooms\": []}"] {
            assert!(!is_of_first_alan(damaged.as_bytes()));
        }
    }

    #[test]
    fn each_front_desk_has_an_owner_key_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let vault = open(dir.path()).unwrap();
        let me = vault.load().unwrap().device.id();
        let other = new_secret().id();
        assert!(!vault.has_owner_key(&desk().id).unwrap());
        assert_eq!(refusal(vault.owner_proof(&desk().id)), Refused::NotAllowed);
        let setup = new_secret();
        let (id, backup) = vault.create_owner_key(&desk(), &setup.id()).unwrap();
        let (key, of) = read_backup(&backup);
        assert_eq!((key.id(), of), (id, desk()));
        assert!(vault.has_owner_key(&desk().id).unwrap() && !vault.has_owner_key(&other).unwrap());
        let proof = vault.owner_proof(&desk().id).unwrap();
        assert_eq!(proof, owner_proof(&key, &desk().id, &me));

        // Nothing replaces it, or the front desk would have no owner any more.
        assert_eq!(
            refusal(vault.create_owner_key(&desk(), &setup.id())),
            Refused::Conflict
        );
        let stranger = vault.restore_owner_key(&desk().id, &new_secret());
        assert_eq!(refusal(stranger), Refused::Conflict);
        assert!(!vault.restore_owner_key(&desk().id, &key).unwrap());
        assert_eq!(vault.owner_proof(&desk().id).unwrap(), proof);

        // Until the user has kept the backup code, the same setup link shows it again, also after a restart.
        drop(vault);
        let vault = open(dir.path()).unwrap();
        assert_eq!(vault.backup_again(&desk(), &new_secret()).unwrap(), None);
        assert_eq!(vault.backup_again(&desk(), &setup).unwrap(), Some(backup));
        vault.backup_kept(&desk().id).unwrap();
        vault.backup_kept(&desk().id).unwrap();
        assert_eq!(vault.backup_again(&desk(), &setup).unwrap(), None);

        vault.delete_owner_key(&desk().id).unwrap();
        assert!(!vault.has_owner_key(&desk().id).unwrap());
        assert!(vault.restore_owner_key(&desk().id, &key).unwrap());
    }

    fn payload(content: &impl Serialize) -> Vec<u8> {
        serde_json::to_vec(content).unwrap()
    }

    fn room_doc(room: Id) -> RoomDoc {
        RoomDoc {
            format: FORMAT,
            room,
            version: 1,
            created_by: Id::from_bytes([1; 32]),
            more: More::new(),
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
        let (room, backup) = vault.create_room_key(&desk()).unwrap();
        let (secret, _) = read_backup(&backup);
        let key = RoomKey { vault, room };
        let far = Signed::new(room_doc(room), &key).unwrap();
        assert_eq!(far, Signed::new(room_doc(room), &secret).unwrap());
        assert!(far.envelope().open().is_ok());
    }

    #[test]
    fn a_room_key_signs_only_documents_of_its_room() {
        let dir = tempfile::tempdir().unwrap();
        let (vault, _, owner) = owner(dir.path());
        let (room, _) = vault.create_room_key(&desk()).unwrap();
        let (other, _) = vault.create_room_key(&desk()).unwrap();
        let sign = |kind: &str, payload: &[u8]| vault.sign(&room, kind, payload);

        let base64 = |bytes: &[u8]| data_encoding::BASE64.encode(bytes);
        let invite = |room: Id| {
            payload(&json!({
                "format": 3, "room": room, "invite": "03".repeat(32), "expires": 2_000_000_000,
                "secret": "04".repeat(32), "lock": base64(&[7; 80]),
            }))
        };
        assert!(sign("room", &payload(&room_doc(room))).is_ok());
        assert!(sign("invite", &invite(room)).is_ok());

        let refused = |kind: &str, payload: &[u8]| refusal(sign(kind, payload));
        assert_eq!(refused("room", &payload(&room_doc(other))), Refused::WrongSigner);
        assert_eq!(refused("invite", &invite(other)), Refused::WrongSigner);
        let registry = payload(&json!({
            "format": 3, "version": 1, "owners": [], "creators": [], "no_creators": [], "banned": [],
        }));
        assert_eq!(refused("registry", &registry), Refused::WrongSigner);
        let pass = json!({"format": 3, "pass": room, "uses": 1, "expires": 2_000_000_000, "create": true});
        assert_eq!(refused("pass", &payload(&pass)), Refused::WrongSigner);
        assert_eq!(refused("room", &registry), Refused::BadPayload);
        let join = payload(&json!({
            "format": 3, "room": room, "invite": room, "id": room, "name": base64(&[0; 76]), "device_sig": "00".repeat(64),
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
        // Not with the owner key either.
        let with_owner = vault.sign(&owner.id(), "room", &payload(&room_doc(owner.id())));
        assert_eq!(refusal(with_owner), Refused::NotAllowed);
    }

    #[test]
    fn a_registry_grows_by_one_change_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let (vault, at, _) = owner(dir.path());
        let me = vault.load().unwrap().device.id();
        let device = Id::from_bytes([7; 32]);
        let ban = |banned| RegistryChange::Ban { device, banned };
        let creator = |allowed| RegistryChange::Creator { device, allowed };
        let content = |e: &Envelope| e.open_as::<Registry>().unwrap().content().clone();
        let sign = |change: &RegistryChange, base: &Envelope| vault.sign_registry(&at, change, Some(base));
        let elsewhere = vault.sign_registry(&device, &ban(true), None);
        assert_eq!(refusal(elsewhere), Refused::NotAllowed);

        let first = vault.sign_registry(&at, &RegistryChange::Join, None).unwrap();
        assert_eq!((content(&first).version, content(&first).owners), (1, vec![me]));
        let second = sign(&creator(true), &first).unwrap();
        assert_eq!((content(&second).version, content(&second).owners), (2, vec![me]));
        assert_eq!(content(&second).creators, [device]);
        // Again, because the front desk did not get it.
        assert!(sign(&creator(true), &first).is_ok());
        let third = sign(&creator(false), &second).unwrap();
        assert!(content(&third).creators.is_empty());
        assert_eq!(content(&third).no_creators, [device]);
        let fourth = sign(&creator(true), &third).unwrap();
        assert!(content(&fourth).no_creators.is_empty());
        let fifth = sign(&ban(true), &fourth).unwrap();
        assert_eq!(content(&fifth).banned, [device]);
        let sixth = sign(&RegistryChange::InvitesLetIn(false), &fifth).unwrap();
        assert_eq!(content(&sixth).invites_let_in, Some(false));
        assert_eq!(content(&sixth).banned, [device]);
        assert!(content(&sign(&ban(false), &sixth).unwrap()).banned.is_empty());

        // An old one would undo what came after it.
        assert_eq!(refusal(sign(&creator(true), &first)), Refused::Older);
        let from_nothing = vault.sign_registry(&at, &creator(true), None);
        assert_eq!(refusal(from_nothing), Refused::Older);
        // Another front desk counts for itself.
        let other = Desk { id: device, ..desk() };
        vault.create_owner_key(&other, &new_secret().id()).unwrap();
        assert!(vault.sign_registry(&device, &RegistryChange::Join, None).is_ok());

        // What changes nothing would only raise the version of an old one.
        for (done, base) in [
            (RegistryChange::Join, &first),
            (creator(true), &second),
            (ban(true), &fifth),
            (RegistryChange::InvitesLetIn(false), &sixth),
        ] {
            assert_eq!(refusal(sign(&done, base)), Refused::Conflict);
        }
        drop(vault);
        let vault = open(dir.path()).unwrap();
        let from_nothing = vault.sign_registry(&at, &RegistryChange::Join, None);
        assert_eq!(refusal(from_nothing), Refused::Older);
    }

    #[test]
    fn a_registry_of_somebody_else_is_no_base() {
        let dir = tempfile::tempdir().unwrap();
        let (vault, at, owner) = owner(dir.path());
        let first = vault.sign_registry(&at, &RegistryChange::Join, None).unwrap();
        let registry = first.open_as::<Registry>().unwrap().content().clone();
        let forged = Signed::new(registry, &new_secret()).unwrap().into_envelope();
        let change = RegistryChange::Ban {
            device: Id::from_bytes([7; 32]),
            banned: true,
        };
        let sign = |base: &Envelope| refusal(vault.sign_registry(&at, &change, Some(base)));
        assert_eq!(sign(&forged), Refused::WrongSigner);
        let altered = Envelope {
            by: owner.id().to_string(),
            ..forged
        };
        assert_eq!(sign(&altered), Refused::BadSignature);
    }

    #[test]
    fn a_pass_has_the_right_shape_and_there_are_not_many() {
        let dir = tempfile::tempdir().unwrap();
        let (vault, at, owner) = owner(dir.path());
        let good = Terms {
            pass: new_secret().id(),
            uses: 1,
            expires: unix_now() + 3600,
            create: false,
        };
        let sign = |terms: Terms| vault.sign_pass(&at, &terms);
        let with = |uses, expires| Terms {
            uses,
            expires,
            ..good.clone()
        };
        assert_eq!(refusal(vault.sign_pass(&good.pass, &good)), Refused::NotAllowed);
        assert_eq!(refusal(sign(with(0, good.expires))), Refused::Limit);
        assert_eq!(refusal(sign(with(MAX_USES + 1, good.expires))), Refused::Limit);
        assert_eq!(refusal(sign(with(1, unix_now()))), Refused::Expired);
        let far = unix_now() + LONGEST_PASS + 60;
        assert_eq!(refusal(sign(with(1, far))), Refused::TooFarAhead);
        let signed = sign(good.clone()).unwrap().open_as::<Pass>().unwrap();
        assert_eq!((*signed.by(), signed.content().pass), (owner.id(), good.pass));

        // What was refused did not count.
        for _ in 1..PASSES_PER_HOUR {
            sign(good.clone()).unwrap();
        }
        assert_eq!(refusal(sign(good)), Refused::Limit);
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
        let change = RegistryChange::Creator {
            device: Id::from_bytes([7; 32]),
            allowed: true,
        };
        let json = serde_json::to_string(&change).unwrap();
        assert_eq!(serde_json::from_str::<RegistryChange>(&json).unwrap(), change);
    }
}
