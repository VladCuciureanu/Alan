//! Alan's root certificate among those that this PC trusts.

use std::{mem::ManuallyDrop, slice};

use alan_pki::Cert;
use anyhow::{Context as _, Result};
use windows::{
    Win32::Security::Cryptography::{
        CERT_CONTEXT, CERT_OPEN_STORE_FLAGS, CERT_QUERY_ENCODING_TYPE, CERT_STORE_ADD_REPLACE_EXISTING,
        CERT_STORE_PROV_SYSTEM_W, CERT_SYSTEM_STORE_LOCAL_MACHINE, CertAddEncodedCertificateToStore,
        CertCloseStore, CertDeleteCertificateFromStore, CertDuplicateCertificateContext,
        CertEnumCertificatesInStore, CertFreeCertificateContext, CertOpenStore, HCERTSTORE,
        X509_ASN_ENCODING,
    },
    core::w,
};

use crate::authority::is_ours;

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

    fn contexts(&self) -> Result<Vec<Context>> {
        let mut found = Vec::new();
        let mut last: *mut CERT_CONTEXT = std::ptr::null_mut();
        // SAFETY: the enumeration frees each context when it goes on; what is kept are copies.
        unsafe {
            loop {
                last = CertEnumCertificatesInStore(self.0, (!last.is_null()).then_some(last.cast_const()));
                if last.is_null() {
                    return Ok(found);
                }
                found.push(Context(CertDuplicateCertificateContext(Some(last))));
            }
        }
    }

    /// Takes back the trust in all that Alan ever added, except for this one.
    pub fn remove_others(&self, keep: Option<&Cert>) -> Result<()> {
        for context in self.contexts()? {
            let cert = context.cert();
            if Some(&cert) != keep && is_ours(&cert) {
                // SAFETY: frees the context, also on an error, so it must not be freed again.
                unsafe { CertDeleteCertificateFromStore(ManuallyDrop::new(context).0) }
                    .context("cannot remove a certificate")?;
            }
        }
        Ok(())
    }
}

/// One certificate in the list, as Windows holds it.
struct Context(*mut CERT_CONTEXT);

impl Context {
    fn cert(&self) -> Cert {
        // SAFETY: valid until it is freed, and the bytes are copied.
        unsafe {
            let context = &*self.0;
            let bytes = slice::from_raw_parts(context.pbCertEncoded, context.cbCertEncoded as usize);
            Cert(bytes.to_vec())
        }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: ours, and freed only here.
        unsafe {
            let _ = CertFreeCertificateContext(Some(self.0));
        }
    }
}

#[cfg(test)]
pub mod tests {
    use windows::Win32::Security::Cryptography::CERT_STORE_PROV_MEMORY;

    use super::*;

    impl Roots {
        pub fn all(&self) -> Result<Vec<Cert>> {
            Ok(self.contexts()?.iter().map(Context::cert).collect())
        }

        pub fn in_memory() -> Self {
            let none = (CERT_QUERY_ENCODING_TYPE(0), CERT_OPEN_STORE_FLAGS(0));
            // SAFETY: a list in memory needs nothing else.
            Roots(unsafe { CertOpenStore(CERT_STORE_PROV_MEMORY, none.0, None, none.1, None) }.unwrap())
        }
    }

    /// Of another program that is also called Alan, without a limit to `.alan`.
    pub fn foreign() -> Vec<u8> {
        let mut params = rcgen::CertificateParams::default();
        let name = &mut params.distinguished_name;
        name.push(rcgen::DnType::OrganizationName, "Alan");
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let key = rcgen::KeyPair::generate().unwrap();
        params.self_signed(&key).unwrap().der().to_vec()
    }
}
