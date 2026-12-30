//! `https://` for names that no public authority knows. Every Alan has an authority of his own, which only his PC trusts. The
//! site's side shows its public key, and each player's Alan certifies that key for the names that lead there in his own list.
//! So a browser talks with the site itself: nobody in between reads anything, not even Alan.

use std::{
    collections::HashMap,
    fs,
    net::Ipv4Addr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use alan_core::Id;
use alan_pki::{Authority, OffsetDateTime, SiteKey};
use anyhow::{Context, Result, ensure};
use rustls::{
    ServerConfig,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
};
use tokio::sync::watch;

use crate::{book::Book, store::write_atomically, util::lock};

/// A certificate is made again when it is this old, and also when a name changes. It is good for two weeks.
pub const RENEW: Duration = Duration::from_secs(24 * 3600);
/// Names in one certificate.
pub const MAX_NAMES: usize = 100;
/// Enough for `MAX_NAMES` of the longest ones.
const MAX_CERTIFICATE: usize = 32 * 1024;
/// A browser may be there before the certificate.
const PATIENCE: Duration = Duration::from_secs(3);

/// Whoever signs for this PC.
pub trait Certifier: Send + Sync {
    /// `key`: the public key of a site, as DER. The first certificate is the site's, then come those that lead to the root.
    fn certify(&self, key: &[u8], names: &[String]) -> Result<Vec<Vec<u8>>>;
}

/// Certifies with this authority, after a look at what is asked for.
pub fn certify(authority: &Authority, key: &[u8], names: &[String]) -> Result<Vec<Vec<u8>>> {
    ensure!(names.len() <= MAX_NAMES, "too many names");
    let chain = authority.certify(key, names, OffsetDateTime::now_utc())?;
    Ok(chain.into_iter().map(|cert| cert.0).collect())
}

/// An authority in a folder that belongs to this process, for servers and tests. Whoever wants to use it must trust `authority.crt`.
pub struct AuthorityFiles(pub PathBuf);

impl AuthorityFiles {
    fn load(&self) -> Result<Authority> {
        let (root, secret) = (self.0.join("authority.crt"), self.0.join("authority.key"));
        if root.exists() && secret.exists() {
            let known = Authority::from_pem(&fs::read_to_string(&root)?, &fs::read_to_string(&secret)?)?;
            if !known.ends_soon(OffsetDateTime::now_utc()) {
                return Ok(known);
            }
        }
        let new = Authority::create(OffsetDateTime::now_utc())?;
        write_atomically(&secret, new.secret_pem().as_bytes())?;
        write_atomically(&root, new.root.pem().as_bytes())?;
        Ok(new)
    }
}

impl Certifier for AuthorityFiles {
    fn certify(&self, key: &[u8], names: &[String]) -> Result<Vec<Vec<u8>>> {
        certify(&self.load()?, key, names)
    }
}

/// The site's side: one key, and for each player what their own Alan says about it.
pub struct Site {
    key: SiteKey,
    players: Mutex<HashMap<Id, Arc<ServerConfig>>>,
    changed: watch::Sender<()>,
}

impl Site {
    pub fn new() -> Result<Arc<Self>> {
        Ok(Arc::new(Site {
            key: SiteKey::new()?,
            players: Mutex::default(),
            changed: watch::Sender::new(()),
        }))
    }

    pub fn public_key(&self) -> Vec<u8> {
        self.key.public()
    }

    /// Only that player ever sees it, so what is wrong in it harms nobody else.
    pub(crate) fn take(&self, player: Id, chain: Vec<Vec<u8>>, book: &Book) -> Result<()> {
        let size: usize = chain.iter().map(Vec::len).sum();
        ensure!(
            (1..=4).contains(&chain.len()) && size <= MAX_CERTIFICATE,
            "not a certificate"
        );
        let chain = chain.into_iter().map(CertificateDer::from).collect();
        let key = PrivatePkcs8KeyDer::from(self.key.private());
        let mut config = ServerConfig::builder_with_provider(iroh_relay::tls::default_provider())
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(chain, key.into())
            .context("a certificate that does not fit")?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let known = book.peers();
        let mut players = lock(&self.players);
        players.retain(|id, _| known.contains(id));
        players.insert(player, Arc::new(config));
        drop(players);
        self.changed.send_replace(());
        Ok(())
    }

    /// For the player at this address. Waits a moment if there is nothing yet.
    pub async fn config(&self, book: &Book, player: Ipv4Addr) -> Option<Arc<ServerConfig>> {
        let mut changed = self.changed.subscribe();
        let search = async {
            loop {
                changed.borrow_and_update();
                let id = book.peer_at(player);
                let found = id.and_then(|id| lock(&self.players).get(&id).cloned());
                if found.is_some() || changed.changed().await.is_err() {
                    return found;
                }
            }
        };
        tokio::time::timeout(PATIENCE, search).await.ok().flatten()
    }
}
