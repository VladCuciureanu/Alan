//! Keys on disk, encrypted by Windows (DPAPI) for the account that runs this: SYSTEM. Whoever copies the file, also an
//! administrator from a backup, cannot read it elsewhere. The machine-wide kind of encryption would open it to every
//! program on this PC that gets hold of the file.

use std::{fs, io, path::PathBuf, ptr::null_mut, slice};

use alan_core::Secret;
use alan_net::store::{KeyStore, StoreError, write_atomically};
use data_encoding::HEXLOWER;
use windows::{
    Win32::{
        Foundation::{HLOCAL, LocalFree},
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    },
    core::PCWSTR,
};

const MARK: &[u8] = b"dpapi 1\n";

pub struct ProtectedKeys(pub PathBuf);

impl ProtectedKeys {
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(format!("{name}.key"))
    }
}

impl KeyStore for ProtectedKeys {
    fn read(&self, name: &str) -> Result<Option<Secret>, StoreError> {
        let path = self.path(name);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(StoreError::Io(path, e)),
        };
        let key = |bytes: &[u8]| Some(Secret::from_bytes(bytes.try_into().ok()?));
        if let Some(blob) = bytes.strip_prefix(MARK) {
            let plain = open(blob, name).and_then(|plain| key(&plain));
            return plain.map(Some).ok_or(StoreError::Damaged(path));
        }
        // A plain key, as `alan alan-key create` writes it. Only an administrator can have put it here.
        let plain = HEXLOWER
            .decode(bytes.trim_ascii())
            .ok()
            .and_then(|plain| key(&plain));
        let plain = plain.ok_or(StoreError::Damaged(path))?;
        self.write(name, &plain)?;
        Ok(Some(plain))
    }

    fn write(&self, name: &str, key: &Secret) -> Result<(), StoreError> {
        let path = self.path(name);
        let blob = close(&key.to_bytes(), name).map_err(|e| StoreError::Io(path.clone(), e.into()))?;
        write_atomically(&path, &[MARK, &blob].concat())
    }

    fn delete(&self, name: &str) -> Result<(), StoreError> {
        let path = self.path(name);
        match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(StoreError::Io(path, e)),
            _ => Ok(()),
        }
    }
}

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr().cast_mut(),
    }
}

/// The name goes in, so that one key's file cannot take the place of another's.
fn bound_to(name: &str) -> Vec<u8> {
    format!("alan key {name}").into_bytes()
}

fn close(plain: &[u8], name: &str) -> windows::core::Result<Vec<u8>> {
    let extra = bound_to(name);
    let mut out = empty();
    // SAFETY: the inputs are only read and outlive the call; `take` frees the output.
    unsafe {
        CryptProtectData(
            &blob(plain),
            PCWSTR::null(),
            Some(&blob(&extra)),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )?;
        Ok(take(out))
    }
}

fn open(closed: &[u8], name: &str) -> Option<Vec<u8>> {
    let extra = bound_to(name);
    let mut out = empty();
    // SAFETY: as above.
    unsafe {
        CryptUnprotectData(
            &blob(closed),
            None,
            Some(&blob(&extra)),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
        .ok()?;
        Some(take(out))
    }
}

fn empty() -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    }
}

/// # Safety
/// `out` was filled by one of the two functions, and is not used afterwards.
unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    unsafe {
        let bytes = slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let copy = bytes.to_vec();
        bytes.fill(0);
        LocalFree(Some(HLOCAL(out.pbData.cast())));
        copy
    }
}

#[cfg(test)]
mod tests {
    use alan_net::store::{KeyFiles, Store};

    use super::*;

    #[test]
    fn keys_are_encrypted_and_come_back() {
        let dir = tempfile::tempdir().unwrap();
        let keys = ProtectedKeys(dir.path().into());
        let secret = Secret::from_bytes(&[7; 32]);
        assert!(keys.read("device").unwrap().is_none());
        keys.write("device", &secret).unwrap();
        assert_eq!(keys.read("device").unwrap().unwrap().id(), secret.id());

        let file = fs::read(dir.path().join("device.key")).unwrap();
        assert!(!file.windows(8).any(|w| w == [7; 8]));
        let hex = HEXLOWER.encode(&[7; 32]);
        assert!(!String::from_utf8_lossy(&file).contains(&hex));
        keys.delete("device").unwrap();
        keys.delete("device").unwrap();
        assert!(keys.read("device").unwrap().is_none());
    }

    #[test]
    fn a_changed_or_swapped_file_is_damaged_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let keys = ProtectedKeys(dir.path().into());
        let damaged = |name| matches!(keys.read(name), Err(StoreError::Damaged(_)));
        keys.write("device", &Secret::from_bytes(&[7; 32])).unwrap();
        let file = dir.path().join("device.key");
        fs::copy(&file, dir.path().join("alan.key")).unwrap();
        assert!(damaged("alan"));
        let mut bytes = fs::read(&file).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        for content in [&bytes[..], b"", MARK, b"nonsense"] {
            fs::write(&file, content).unwrap();
            assert!(damaged("device"));
            assert_eq!(fs::read(&file).unwrap(), content);
        }
    }

    #[test]
    fn a_plain_key_is_encrypted_when_it_is_first_read() {
        let dir = tempfile::tempdir().unwrap();
        let secret = Secret::from_bytes(&[9; 32]);
        KeyFiles(dir.path().into()).write("alan", &secret).unwrap();
        let keys = std::sync::Arc::new(ProtectedKeys(dir.path().into()));
        let store = Store::open(dir.path(), keys).unwrap().store;
        assert_eq!(store.alan_key().unwrap().unwrap().id(), secret.id());
        assert!(fs::read(dir.path().join("alan.key")).unwrap().starts_with(MARK));
        assert_eq!(store.alan_key().unwrap().unwrap().id(), secret.id());
    }
}
