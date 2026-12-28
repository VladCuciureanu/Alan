//! Alan's root certificate among those that this PC trusts.

use std::path::Path;

use anyhow::{Context, Result, ensure};
use windows::{
    Win32::Security::Cryptography::{
        CERT_CONTEXT, CERT_OPEN_STORE_FLAGS, CERT_QUERY_ENCODING_TYPE, CERT_SHA256_HASH_PROP_ID,
        CERT_STORE_ADD_REPLACE_EXISTING, CERT_STORE_PROV_SYSTEM_W, CERT_SYSTEM_STORE_LOCAL_MACHINE,
        CertAddEncodedCertificateToStore, CertCloseStore, CertDeleteCertificateFromStore,
        CertDuplicateCertificateContext, CertEnumCertificatesInStore, CertGetCertificateContextProperty,
        CertOpenStore, HCERTSTORE, X509_ASN_ENCODING,
    },
    core::w,
};

/// Next to the program. Without it, this version comes without certificate.
pub const ROOT: &str = "root.crt";
/// Next to the program: SHA-256 fingerprints of roots that must go, one per line.
pub const OLD: &str = "old-roots.txt";

type Fingerprint = [u8; 32];

pub struct Roots(HCERTSTORE);

impl Drop for Roots {
    fn drop(&mut self) {
        // SAFETY: open, and ours.
        unsafe {
            let _ = CertCloseStore(Some(self.0), 0);
        }
    }
}

impl Roots {
    pub fn of_this_pc() -> Result<Self> {
        // SAFETY: the name is a constant.
        let store = unsafe {
            CertOpenStore(
                CERT_STORE_PROV_SYSTEM_W,
                CERT_QUERY_ENCODING_TYPE(0),
                None,
                CERT_OPEN_STORE_FLAGS(CERT_SYSTEM_STORE_LOCAL_MACHINE),
                Some(w!("Root").as_ptr().cast()),
            )
        };
        Ok(Roots(
            store.context("cannot open the list of trusted certificates")?,
        ))
    }

    pub fn add(&self, der: &[u8]) -> Result<()> {
        // SAFETY: the bytes are copied.
        unsafe {
            CertAddEncodedCertificateToStore(
                Some(self.0),
                X509_ASN_ENCODING,
                der,
                CERT_STORE_ADD_REPLACE_EXISTING,
                None,
            )
        }
        .context("cannot add the certificate")
    }

    /// How many there were.
    pub fn remove(&self, fingerprints: &[Fingerprint]) -> Result<usize> {
        let mut found = Vec::new();
        let mut last: *mut CERT_CONTEXT = std::ptr::null_mut();
        // SAFETY: the enumeration frees each context when it goes on; those to delete are kept as copies.
        unsafe {
            loop {
                last = CertEnumCertificatesInStore(self.0, (!last.is_null()).then_some(last.cast_const()));
                if last.is_null() {
                    break;
                }
                let mut hash = Fingerprint::default();
                let mut length = hash.len() as u32;
                let hash_at = Some(hash.as_mut_ptr().cast());
                let known =
                    CertGetCertificateContextProperty(last, CERT_SHA256_HASH_PROP_ID, hash_at, &mut length);
                if known.is_ok() && fingerprints.contains(&hash) {
                    found.push(CertDuplicateCertificateContext(Some(last)));
                }
            }
            let count = found.len();
            for one in found {
                // Frees the copy, also on an error.
                CertDeleteCertificateFromStore(one).context("cannot remove a certificate")?;
            }
            Ok(count)
        }
    }
}

/// A root that this program is willing to install: for `.alan` and nothing else.
pub fn read_root(path: &Path) -> Result<(Vec<u8>, Fingerprint)> {
    let bundle = alan_pki::read(path)?;
    ensure!(bundle.key.is_none(), "{} holds a private key", path.display());
    let [cert] = &bundle.certs[..] else {
        anyhow::bail!("{} must hold one certificate", path.display());
    };
    let domains = cert.permitted_domains()?;
    ensure!(
        domains == ["alan"],
        "{} is not limited to .alan: {domains:?}",
        path.display()
    );
    let der = pem::parse(std::fs::read(path)?)?.into_contents();
    Ok((der, fingerprint(&cert.fingerprint())?))
}

pub fn read_old(path: &Path) -> Result<Vec<Fingerprint>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    let lines = text.lines().map(|l| l.split('#').next().unwrap_or("").trim());
    lines.filter(|l| !l.is_empty()).map(fingerprint).collect()
}

fn fingerprint(text: &str) -> Result<Fingerprint> {
    let hex: String = text.chars().filter(|c| *c != ':').collect();
    let bytes = data_encoding::HEXUPPER_PERMISSIVE.decode(hex.as_bytes()).ok();
    bytes
        .and_then(|b| b.try_into().ok())
        .with_context(|| format!("{text:?} is no SHA-256 fingerprint"))
}

#[cfg(test)]
mod tests {
    use windows::Win32::Security::Cryptography::CERT_STORE_PROV_MEMORY;

    use super::*;

    /// A list in memory only.
    fn list() -> Roots {
        let none = (CERT_QUERY_ENCODING_TYPE(0), CERT_OPEN_STORE_FLAGS(0));
        Roots(unsafe { CertOpenStore(CERT_STORE_PROV_MEMORY, none.0, None, none.1, None) }.unwrap())
    }

    #[test]
    fn roots_are_added_and_only_listed_ones_removed() {
        let dir = tempfile::tempdir().unwrap();
        let now = time::OffsetDateTime::now_utc();
        let root = |name: &str| {
            alan_pki::init(&dir.path().join(name), now).unwrap();
            read_root(&dir.path().join(name).join("root.crt")).unwrap()
        };
        let (old, new) = (root("old"), root("new"));
        let list = list();
        list.add(&old.0).unwrap();
        list.add(&new.0).unwrap();
        list.add(&new.0).unwrap(); // installing again

        let file = dir.path().join("old-roots.txt");
        let hex = data_encoding::HEXUPPER.encode(&old.1);
        std::fs::write(&file, format!("# comment\n\n{hex} # 2026\n")).unwrap();
        let listed = read_old(&file).unwrap();
        assert_eq!(listed, [old.1]);
        assert_eq!(list.remove(&listed).unwrap(), 1);
        assert_eq!(list.remove(&listed).unwrap(), 0);
        assert_eq!(list.remove(&[new.1]).unwrap(), 1);
        std::fs::write(&file, "1234").unwrap();
        assert!(read_old(&file).is_err());
    }

    #[test]
    fn a_root_without_limits_or_with_a_key_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        alan_pki::init(&dir.path().join("ca"), time::OffsetDateTime::now_utc()).unwrap();
        for wrong in ["root.key", "intermediate.pem"] {
            assert!(read_root(&dir.path().join("ca").join(wrong)).is_err(), "{wrong}");
        }
    }
}
