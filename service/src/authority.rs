//! This PC's own authority for `https://` in Alan. All Windows accounts share it, because Windows trusts it for all of them.
//! It can vouch for nothing but `.alan`, and only SYSTEM and administrators can read its key.

use std::path::{Path, PathBuf};

use alan_net::{https, store::write_atomically};
use alan_pki::{Authority, Cert, OffsetDateTime};
use anyhow::{Context, Result, ensure};
use tracing::{info, warn};

use crate::{keys, roots::Roots};

/// The certificate that Windows trusts.
const ROOT: &str = "authority.crt";
/// What signs with it.
const KEY: &str = "authority.key";

pub struct OwnAuthority(Authority);

impl OwnAuthority {
    /// Makes one if there is none, or if it ends soon.
    pub fn open(folder: &Path) -> Result<Self> {
        let now = OffsetDateTime::now_utc();
        match load(folder) {
            Ok(Some(known)) if !known.ends_soon(now) => return Ok(OwnAuthority(known)),
            Ok(_) => {}
            Err(e) => warn!("a new authority takes the place of a damaged one: {e:#}"),
        }
        let new = Authority::create(now)?;
        let secret = keys::close_for_this_pc(new.secret_pem().as_bytes(), KEY)?;
        write_atomically(&folder.join(KEY), &secret)?;
        write_atomically(&folder.join(ROOT), new.root.pem().as_bytes())?;
        info!("made an authority for .alan on this PC");
        Ok(OwnAuthority(new))
    }

    /// Has Windows trust this one, and none that was here before it.
    pub fn trust(&self, roots: &Roots) -> Result<()> {
        roots.add(&self.0.root.0)?;
        roots.remove_others(Some(&self.0.root))
    }

    pub fn certify(&self, key: &[u8], names: &[String]) -> Result<Vec<Vec<u8>>> {
        https::certify(&self.0, key, names)
    }
}

fn load(folder: &Path) -> Result<Option<Authority>> {
    let (root, key) = (folder.join(ROOT), folder.join(KEY));
    if !root.exists() || !key.exists() {
        return Ok(None);
    }
    let secret = keys::open(&std::fs::read(&key)?, KEY).context("its key cannot be read")?;
    let root = std::fs::read_to_string(&root)?;
    Authority::from_pem(&root, std::str::from_utf8(&secret)?).map(Some)
}

/// For the uninstaller: the trust goes first.
pub fn remove(folder: &Path, is_safe: bool, roots: &Roots) -> Result<()> {
    roots.remove_others(None)?;
    // In a folder that somebody else has planted, nothing is ours.
    if !is_safe {
        return Ok(());
    }
    for file in [KEY, ROOT] {
        let file: PathBuf = folder.join(file);
        if file.exists() {
            std::fs::remove_file(&file).with_context(|| format!("cannot delete {}", file.display()))?;
        }
    }
    Ok(())
}

/// Whether Alan made this root, now or in an older version: it is called so, and good for `.alan` only.
pub fn is_ours(root: &Cert) -> bool {
    let named = |root: &Cert| -> Result<bool> {
        let x509 = root.x509()?;
        let mut names = x509.subject().iter_organization();
        ensure!(root.permitted_domains()? == ["alan"]);
        Ok(names.any(|name| name.as_str().is_ok_and(|name| name == "Alan")))
    };
    named(root).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use alan_pki::SiteKey;

    use super::*;

    #[test]
    fn it_is_made_once_and_its_key_is_not_readable() {
        let dir = tempfile::tempdir().unwrap();
        let first = OwnAuthority::open(dir.path()).unwrap();
        let again = OwnAuthority::open(dir.path()).unwrap();
        assert_eq!(first.0.root, again.0.root);
        let key = std::fs::read(dir.path().join(KEY)).unwrap();
        assert!(!String::from_utf8_lossy(&key).contains("PRIVATE KEY"));

        std::fs::write(dir.path().join(KEY), "nonsense").unwrap();
        let new = OwnAuthority::open(dir.path()).unwrap();
        assert_ne!(first.0.root, new.0.root);
    }

    #[test]
    fn windows_trusts_the_newest_and_forgets_it_with_alan() {
        let dir = tempfile::tempdir().unwrap();
        let list = Roots::in_memory();
        // Somebody else's, which only looks alike.
        let foreign = crate::roots::tests::foreign();
        list.add(&foreign).unwrap();
        let old = OwnAuthority::open(dir.path()).unwrap();
        old.trust(&list).unwrap();
        old.trust(&list).unwrap();
        assert_eq!(list.all().unwrap().len(), 2);
        std::fs::remove_file(dir.path().join(ROOT)).unwrap();
        let new = OwnAuthority::open(dir.path()).unwrap();
        new.trust(&list).unwrap();
        let mut all = list.all().unwrap();
        all.sort_by_key(|cert| cert.0 != foreign);
        assert_eq!(all, [Cert(foreign.clone()), new.0.root.clone()]);

        remove(dir.path(), false, &list).unwrap();
        assert_eq!(list.all().unwrap(), [Cert(foreign)]);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
        remove(dir.path(), true, &list).unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn it_certifies_names_of_alan_only() {
        let dir = tempfile::tempdir().unwrap();
        let own = OwnAuthority::open(dir.path()).unwrap();
        let key = SiteKey::new().unwrap().public();
        let ask = |name: &str| own.certify(&key, &[name.to_string()]);
        assert_eq!(ask("shop.treehouse.alan").unwrap().len(), 2);
        for wrong in ["example.com", "*.treehouse.alan", "treehouse.alan"] {
            assert!(ask(wrong).is_err(), "{wrong}");
        }
        let many: Vec<String> = (0..101).map(|n| format!("n{n}.treehouse.alan")).collect();
        assert!(own.certify(&key, &many).is_err());
    }
}
