//! A new version of Alan: found, downloaded and checked here, and installed after a click.
//!
//! The version list names a version and its signature. The signature covers the installer's bytes and its file name, and
//! so the program, the version and the kind of PC. Nothing else in the list or on its server is believed.
//!
//! The downloaded file lies where every program of the user can change it. So after the click the installed Alan runs once
//! more with admin rights, copies the file to a folder that only administrators can write to, checks that copy, and
//! starts it. `installer/UPDATES.md` has the whole way.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use minisign_verify::{PublicKey, Signature};
use reqwest::{Client, Url, redirect};
use semver::Version;
use serde::Deserialize;
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tokio::sync::{Notify, watch};

use crate::admin::elevated;
use crate::service::Failure;

/// Both are given when the installer is built. Without them there are no updates.
const LIST: Option<&str> = option_env!("ALAN_UPDATE_LIST");
const KEY: Option<&str> = option_env!("ALAN_UPDATE_KEY");

/// The kind of PC in the version list.
const SYSTEM: &str = "windows-x86_64";
const LONGEST_LIST: u64 = 64 * 1024;
const LARGEST_INSTALLER: u64 = 100 * 1024 * 1024;

const DAY: Duration = Duration::from_secs(24 * 3600);
/// Without internet, or while the list cannot be read.
const RETRY: Duration = Duration::from_secs(3600);
/// Between two looks, however often the window asks.
const PAUSE: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 60_000 });

/// The word that starts this program for its work with admin rights.
const INSTALL: &str = "install-update";

fn installer_name(version: &Version) -> String {
    format!("Alan_{version}_x64-setup.exe")
}

/// What the server answers. More fields may come later.
#[derive(Deserialize)]
struct List {
    version: Version,
    signatures: std::collections::HashMap<String, String>,
}

/// An installer that was checked when it was downloaded, and is checked again before it runs.
#[derive(Debug, Clone, PartialEq)]
struct Ready {
    version: Version,
    file: PathBuf,
}

struct Source {
    list: Url,
    key: PublicKey,
    own: Version,
    largest: u64,
}

impl Source {
    fn built_in() -> Option<Source> {
        // The only one there is an installer for
        if !cfg!(all(windows, target_arch = "x86_64")) {
            return None;
        }
        Source::new(LIST?, KEY?, env!("CARGO_PKG_VERSION"))
    }

    fn new(list: &str, key: &str, own: &str) -> Option<Source> {
        Some(Source {
            list: Url::parse(list).ok().filter(is_allowed)?,
            key: PublicKey::from_base64(key).ok()?,
            own: Version::parse(own).ok()?,
            largest: LARGEST_INSTALLER,
        })
    }

    /// The version of a genuine installer that is newer than this program.
    fn check(&self, installer: &[u8], signature: &str) -> Result<Version> {
        let signature = Signature::decode(signature)?;
        self.key.verify(installer, &signature, false)?;
        // Signed as well: `timestamp:…`, `file:…` and `version:…`, with tabs between them
        let signed = |name: &str| {
            let mut fields = signature.trusted_comment().split('\t');
            fields.find_map(|field| field.strip_prefix(name)?.strip_prefix(':'))
        };
        let version = Version::parse(signed("version").context("signed without a version")?)?;
        ensure!(version.build.is_empty(), "{version} has no clear order");
        ensure!(
            signed("file") == Some(&installer_name(&version)),
            "for another program or another kind of PC"
        );
        ensure!(version > self.own, "{version} is not newer than {}", self.own);
        Ok(version)
    }

    /// Looks for a version above `known`, and leaves its installer in `folder`.
    async fn look(&self, folder: &Path, known: Option<&Version>) -> Result<Option<Ready>> {
        let client = client()?;
        let list = fetch(&client, self.list.clone(), LONGEST_LIST).await?;
        let list: List = serde_json::from_slice(&list)?;
        if list.version <= *known.unwrap_or(&self.own) {
            return Ok(None);
        }
        let signature = list.signatures.get(SYSTEM).context("nothing for this PC")?;
        // Beside the list, so that the list cannot send anybody elsewhere
        let address = self.list.join(&installer_name(&list.version))?;
        let installer = fetch(&client, address, self.largest).await?;
        let version = self.check(&installer, signature)?;
        ensure!(version == list.version, "the list names another version");

        std::fs::create_dir_all(folder)?;
        let file = folder.join(installer_name(&version));
        std::fs::write(&file, installer)?;
        // Last: without it, the file does not count
        std::fs::write(signature_of(&file), signature)?;
        Ok(Some(Ready { version, file }))
    }

    /// The newest installer of an earlier look. Whatever else is in the folder goes.
    fn kept(&self, folder: &Path) -> Option<Ready> {
        let files = std::fs::read_dir(folder)
            .ok()?
            .flatten()
            .map(|entry| entry.path());
        let newest = files
            .filter(|file| file.extension().is_some_and(|end| end == "exe"))
            .filter_map(|file| {
                let version = self.read(&file).ok()?.1;
                Some(Ready { version, file })
            })
            .max_by(|a, b| a.version.cmp(&b.version));
        let wanted = newest
            .as_ref()
            .map(|one| [one.file.clone(), signature_of(&one.file)]);
        for entry in std::fs::read_dir(folder).ok()?.flatten() {
            if !wanted.iter().flatten().any(|file| *file == entry.path()) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        newest
    }

    /// The bytes that were checked, not whatever the file holds by now.
    fn read(&self, file: &Path) -> Result<(Vec<u8>, Version)> {
        let installer = read_up_to(file, self.largest)?;
        let signature = String::from_utf8(read_up_to(&signature_of(file), LONGEST_LIST)?)?;
        let version = self.check(&installer, &signature)?;
        Ok((installer, version))
    }

    /// Makes `folder` anew with the checked installer in it. What `file` holds before or afterwards does not matter.
    fn take(&self, file: &Path, folder: &Path) -> Result<PathBuf> {
        let (installer, version) = self.read(file)?;
        if folder.exists() {
            // Fails while an earlier installer still runs
            std::fs::remove_dir_all(folder)?;
        }
        std::fs::create_dir(folder)?;
        let own = folder.join(installer_name(&version));
        std::fs::write(&own, installer)?;
        Ok(own)
    }
}

fn signature_of(file: &Path) -> PathBuf {
    file.with_extension("minisig")
}

fn read_up_to(file: &Path, most: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(file)?
        .take(most + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= most, "{} is too large", file.display());
    Ok(bytes)
}

/// Tests have their server on this PC. A real Alan has only https.
fn is_allowed(address: &Url) -> bool {
    address.scheme() == "https" || cfg!(test) && address.host_str() == Some("127.0.0.1")
}

fn client() -> Result<Client> {
    // Fails if there is one already, which is as good
    #[allow(deprecated)] // for want of post-quantum algorithms, but nothing here is secret
    let _ = rustls::crypto::ring::default_provider().install_default();
    let follow = redirect::Policy::custom(|next| {
        if !is_allowed(next.url()) {
            next.error("not https")
        } else if next.previous().len() > 5 {
            next.error("too many redirects")
        } else {
            next.follow()
        }
    });
    Ok(Client::builder()
        .user_agent("Alan")
        .https_only(!cfg!(test))
        .redirect(follow)
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(30))
        .timeout(RETRY)
        .build()?)
}

async fn fetch(client: &Client, address: Url, most: u64) -> Result<Vec<u8>> {
    let mut answer = client.get(address).send().await?.error_for_status()?;
    ensure!(answer.content_length().unwrap_or(0) <= most, "too large");
    let mut bytes = Vec::new();
    while let Some(part) = answer.chunk().await? {
        ensure!((bytes.len() + part.len()) as u64 <= most, "too large");
        bytes.extend_from_slice(&part);
    }
    Ok(bytes)
}

pub struct Updates {
    /// Nothing where Alan was built without updates.
    source: Option<Source>,
    folder: PathBuf,
    ready: watch::Sender<Option<Ready>>,
    /// Somebody said that this Alan is too old: look now.
    wake: Notify,
}

impl Updates {
    /// Looks at the start and once a day. Errors change nothing, and nobody hears of them.
    async fn watch(&self) {
        let Some(source) = &self.source else { return };
        self.ready.send_replace(source.kept(&self.folder));
        loop {
            let known = self.ready.borrow().as_ref().map(|one| one.version.clone());
            let wait = match source.look(&self.folder, known.as_ref()).await {
                Ok(Some(newer)) => {
                    self.ready.send_replace(Some(newer));
                    DAY
                }
                Ok(None) => DAY,
                Err(e) if e.is::<reqwest::Error>() => RETRY,
                // It would be the same bad file again
                Err(_) => DAY,
            };
            let asked = async {
                tokio::time::sleep(PAUSE).await;
                self.wake.notified().await;
            };
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = asked => {}
            }
        }
    }
}

pub fn start(app: &AppHandle) {
    let folder = app.path().app_local_data_dir().ok();
    app.manage(Updates {
        source: folder.as_ref().and_then(|_| Source::built_in()),
        folder: folder.unwrap_or_default().join("update"),
        ready: watch::Sender::new(None),
        wake: Notify::new(),
    });
    let app = app.clone();
    tauri::async_runtime::spawn(async move { app.state::<Updates>().watch().await });
}

/// Answers with the version as soon as there is one, or at once with nothing if this Alan has no updates.
/// `now`: looks at once instead of once a day, because this Alan is too old for the others.
#[tauri::command]
pub async fn update_ready(now: bool, updates: State<'_, Updates>) -> Result<Option<String>, Failure> {
    if updates.source.is_none() {
        return Ok(None);
    }
    if now {
        updates.wake.notify_one();
    }
    let mut ready = updates.ready.subscribe();
    let ready = ready.wait_for(Option::is_some).await;
    let version = ready.ok().and_then(|one| Some(one.as_ref()?.version.to_string()));
    Ok(version)
}

/// Ends this program if the installer runs. Else everything stays as it is.
#[tauri::command]
pub async fn update_install(
    window: WebviewWindow,
    app: AppHandle,
    updates: State<'_, Updates>,
) -> Result<(), Failure> {
    let ready = updates.ready.borrow().clone();
    let ready = ready.ok_or_else(|| Failure::new("no_update", ""))?;
    #[cfg(windows)]
    let owner = window.hwnd().map_or(0, |window| window.0 as isize);
    #[cfg(not(windows))]
    let owner = drop(window);
    let arguments = arguments(&ready.file);
    let started = tauri::async_runtime::spawn_blocking(move || elevated::run(owner, "Alan.exe", &arguments))
        .await
        .unwrap_or_else(|e| Err(Failure::new("admin_failed", e.to_string())));
    match started {
        Ok(()) => crate::tray::quit(&app),
        Err(failure) => {
            // A file that somebody changed goes, and is downloaded again
            let kept = updates
                .source
                .as_ref()
                .and_then(|source| source.kept(&updates.folder));
            if kept.is_none() {
                updates.wake.notify_one();
            }
            updates.ready.send_replace(kept);
            return Err(failure);
        }
    }
    Ok(())
}

/// A path on Windows has no quotes in it, and this one ends in `.exe`, not in a backslash.
fn arguments(file: &Path) -> String {
    format!("{INSTALL} \"{}\"", file.display())
}

/// What `update_install` starts. Nothing if this is an ordinary start.
pub fn with_admin_rights() -> Option<i32> {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    match arguments.as_slice() {
        [word, file] if word == INSTALL => Some(match start_installer(Path::new(file)) {
            Ok(()) => 0,
            Err(_) => 2,
        }),
        _ => None,
    }
}

#[cfg(not(windows))]
fn start_installer(_: &Path) -> Result<()> {
    anyhow::bail!("not made for this system yet")
}

/// Does not wait for the installer, which replaces this program.
#[cfg(windows)]
fn start_installer(file: &Path) -> Result<()> {
    let source = Source::built_in().context("built without updates")?;
    // Users can write everywhere else, and then the copy would be no safer than the original
    let program = elevated::installed("Alan.exe")?;
    ensure!(
        std::env::current_exe()?.canonicalize()? == program.canonicalize()?,
        "not the installed Alan"
    );
    let folder = program.parent().context("no folder")?;
    let installer = source.take(file, &folder.join("update"))?;
    std::process::Command::new(installer)
        // Shows only how far it is, replaces the older version, and starts Alan again as the user
        .args(["/P", "/UPDATE", "/R"])
        .current_dir(folder)
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use base64::prelude::{BASE64_STANDARD as STANDARD, Engine};
    use minisign::{KeyAlgorithm, KeyPair};
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    const LIST: &str = "/files/updates.json";
    const NEWER: &str = "/files/Alan_0.4.0_x64-setup.exe";
    const PROGRAM: &[u8] = b"MZ the new Alan";

    /// Whole answers, by path. It listens on 127.0.0.1 only.
    #[derive(Clone)]
    struct Server {
        address: String,
        answers: Arc<Mutex<HashMap<String, Vec<u8>>>>,
        asked: Arc<Mutex<Vec<String>>>,
    }

    impl Server {
        async fn new() -> Server {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let server = Server {
                address: format!("http://{}", listener.local_addr().unwrap()),
                answers: Arc::default(),
                asked: Arc::default(),
            };
            let own = server.clone();
            tokio::spawn(async move {
                while let Ok((mut socket, _)) = listener.accept().await {
                    let mut request = Vec::new();
                    while !request.ends_with(b"\r\n\r\n") {
                        request.push(socket.read_u8().await.unwrap());
                    }
                    let request = String::from_utf8(request).unwrap();
                    let path = request.split(' ').nth(1).unwrap().to_owned();
                    let answer = own.answers.lock().unwrap().get(&path).cloned();
                    own.asked.lock().unwrap().push(path);
                    let missing = b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
                    let _ = socket.write_all(&answer.unwrap_or(missing.to_vec())).await;
                }
            });
            server
        }

        fn raw(&self, path: &str, head: &str, body: &[u8]) {
            let head = format!("HTTP/1.1 {head}\r\nconnection: close\r\n\r\n");
            let answer = [head.as_bytes(), body].concat();
            self.answers.lock().unwrap().insert(path.into(), answer);
        }

        fn file(&self, path: &str, body: &[u8]) {
            self.raw(path, &format!("200 OK\r\ncontent-length: {}", body.len()), body);
        }

        fn list(&self, version: &str, signature: &str) {
            let list = json!({"version": version, "signatures": {SYSTEM: signature}, "later": 1});
            self.file(LIST, list.to_string().as_bytes());
        }

        fn was_asked(&self, path: &str) -> bool {
            self.asked.lock().unwrap().iter().any(|one| one == path)
        }
    }

    fn new_key() -> KeyPair {
        KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap()
    }

    fn sign(key: &KeyPair, bytes: &[u8], comment: &str) -> String {
        let signed = minisign::sign(None, &key.sk, bytes, Some(comment), None);
        signed.unwrap().into_string()
    }

    fn line(text: &str, n: usize) -> String {
        text.lines().nth(n).unwrap().to_owned()
    }

    fn comment(version: &str) -> String {
        format!("timestamp:1\tfile:Alan_{version}_x64-setup.exe\tversion:{version}")
    }

    struct Try {
        server: Server,
        key: KeyPair,
        source: Source,
        dir: tempfile::TempDir,
    }

    impl Try {
        /// Alan 0.3.3, and a server with a correct 0.4.0.
        async fn new() -> Try {
            let (server, key) = (Server::new().await, new_key());
            let list = format!("{}{LIST}", server.address);
            let source = Source::new(&list, &key.pk.to_base64(), "0.3.3").unwrap();
            server.file(NEWER, PROGRAM);
            server.list("0.4.0", &sign(&key, PROGRAM, &comment("0.4.0")));
            let dir = tempfile::tempdir().unwrap();
            Try {
                server,
                key,
                source,
                dir,
            }
        }

        fn folder(&self) -> PathBuf {
            self.dir.path().join("update")
        }

        async fn look(&self) -> Result<Option<Ready>> {
            self.source.look(&self.folder(), None).await
        }

        /// Refused, and nothing of it stays.
        async fn refuses(&self, why: &str) {
            let error = format!("{:#}", self.look().await.expect_err(why));
            assert!(error.contains(why), "{why}: {error}");
            assert_eq!(self.source.kept(&self.folder()), None, "{why}");
        }
    }

    #[tokio::test]
    async fn a_newer_version_is_kept_until_it_is_installed() {
        let t = Try::new().await;
        let ready = t.look().await.unwrap().unwrap();
        assert_eq!(ready.version, Version::new(0, 4, 0));
        assert_eq!(std::fs::read(&ready.file).unwrap(), PROGRAM);

        // The same list brings nothing twice
        t.server.asked.lock().unwrap().clear();
        let again = t.source.look(&t.folder(), Some(&ready.version)).await;
        assert_eq!(again.unwrap(), None);
        assert!(!t.server.was_asked(NEWER));

        // After a restart it is there without internet, and what does not belong there is gone
        std::fs::write(t.folder().join("Alan_9.0.0_x64-setup.exe"), "other").unwrap();
        assert_eq!(t.source.kept(&t.folder()), Some(ready));
        assert_eq!(std::fs::read_dir(t.folder()).unwrap().count(), 2);

        // Once installed, it is not newer any more
        let after = Source::new(t.source.list.as_str(), &t.key.pk.to_base64(), "0.4.0").unwrap();
        assert_eq!(after.kept(&t.folder()), None);
        assert_eq!(std::fs::read_dir(t.folder()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn wrong_signatures_are_refused() {
        let t = Try::new().await;
        t.server
            .list("0.4.0", &sign(&new_key(), PROGRAM, &comment("0.4.0")));
        t.refuses("different key").await;
        // A stranger who copies the number of the key, which is no secret
        let bytes = |signed: &str| STANDARD.decode(line(signed, 1)).unwrap();
        let good = sign(&t.key, PROGRAM, &comment("0.4.0"));
        let foreign = sign(&new_key(), PROGRAM, &comment("0.4.0"));
        let forged = STANDARD.encode([&bytes(&good)[..10], &bytes(&foreign)[10..]].concat());
        t.server
            .list("0.4.0", &foreign.replace(&line(&foreign, 1), &forged));
        t.refuses("verification failed").await;
        // Another version beside a genuine signature
        let forged = good.replace(&line(&good, 2), &format!("trusted comment: {}", comment("0.5.0")));
        t.server.list("0.5.0", &forged);
        t.server.file("/files/Alan_0.5.0_x64-setup.exe", PROGRAM);
        t.refuses("verification failed").await;
        for nothing in ["", "not a signature"] {
            t.server.list("0.4.0", nothing);
            t.refuses("Invalid encoding").await;
        }
    }

    #[tokio::test]
    async fn a_changed_file_is_refused() {
        let t = Try::new().await;
        t.server.file(NEWER, b"MZ another program");
        t.refuses("verification failed").await;
    }

    #[tokio::test]
    async fn another_program_or_kind_of_pc_is_refused() {
        let t = Try::new().await;
        for file in [
            "Other_0.4.0_x64-setup.exe",
            "Alan_0.4.0_arm64-setup.exe",
            "Alan_0.5.0_x64-setup.exe",
        ] {
            let comment = format!("timestamp:1\tfile:{file}\tversion:0.4.0");
            t.server.list("0.4.0", &sign(&t.key, PROGRAM, &comment));
            t.refuses("for another program").await;
        }
        t.server.list(
            "0.4.0",
            &sign(&t.key, PROGRAM, "timestamp:1\tfile:Alan_0.4.0_x64-setup.exe"),
        );
        t.refuses("without a version").await;
        let list = json!({"version": "0.4.0", "signatures": {"windows-aarch64": "x"}});
        t.server.file(LIST, list.to_string().as_bytes());
        t.refuses("nothing for this PC").await;
    }

    #[tokio::test]
    async fn older_and_equal_versions_are_not_even_downloaded() {
        let t = Try::new().await;
        for version in ["0.3.3", "0.3.2", "0.3.3-rc.1", "0.1.0"] {
            // An old list with its genuine signature, sent again
            t.server.list(version, &sign(&t.key, PROGRAM, &comment(version)));
            assert_eq!(t.look().await.unwrap(), None, "{version}");
        }
        assert_eq!(*t.server.asked.lock().unwrap(), [LIST; 4]);
    }

    #[tokio::test]
    async fn an_old_installer_behind_a_new_number_is_refused() {
        let t = Try::new().await;
        for (old, why) in [
            ("0.3.3", "not newer"),
            ("0.2.0", "not newer"),
            ("0.3.9", "another version"),
        ] {
            t.server.list("0.4.0", &sign(&t.key, PROGRAM, &comment(old)));
            t.refuses(why).await;
        }
        t.server
            .list("0.4.0+1", &sign(&t.key, PROGRAM, &comment("0.4.0+1")));
        t.server.file("/files/Alan_0.4.0+1_x64-setup.exe", PROGRAM);
        t.refuses("no clear order").await;
    }

    #[tokio::test]
    async fn a_replayed_list_does_not_replace_a_newer_download() {
        let t = Try::new().await;
        let known = Version::new(0, 5, 0);
        let found = t.source.look(&t.folder(), Some(&known)).await;
        assert_eq!(found.unwrap(), None);
        assert!(!t.server.was_asked(NEWER));
    }

    #[tokio::test]
    async fn what_is_too_large_is_refused() {
        let mut t = Try::new().await;
        t.source.largest = PROGRAM.len() as u64 - 1;
        t.refuses("too large").await;
        // Without saying how much is coming
        t.server.raw(NEWER, "200 OK", PROGRAM);
        t.refuses("too large").await;
        t.source.largest = PROGRAM.len() as u64;
        t.look().await.unwrap().unwrap();
        t.server
            .raw(LIST, "200 OK", &vec![b' '; LONGEST_LIST as usize + 1]);
        let error = t.look().await.unwrap_err();
        assert!(error.to_string().contains("too large"), "{error}");
    }

    #[tokio::test]
    async fn a_cut_download_is_refused() {
        let t = Try::new().await;
        t.server.raw(NEWER, "200 OK\r\ncontent-length: 15", &PROGRAM[..9]);
        let error = t.look().await.unwrap_err();
        assert!(error.is::<reqwest::Error>(), "tried again soon: {error}");
        assert_eq!(t.source.kept(&t.folder()), None);
        t.server.raw(NEWER, "200 OK", &PROGRAM[..9]);
        t.refuses("verification failed").await;
    }

    #[tokio::test]
    async fn without_internet_nothing_changes() {
        let t = Try::new().await;
        let ready = t.look().await.unwrap().unwrap();
        // A port that nobody listens on
        let free = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap();
        let list = format!("http://{free}{LIST}");
        let offline = Source::new(&list, &t.key.pk.to_base64(), "0.3.3").unwrap();
        let error = offline.look(&t.folder(), None).await.unwrap_err();
        assert!(error.is::<reqwest::Error>());
        assert_eq!(offline.kept(&t.folder()), Some(ready));
    }

    #[tokio::test]
    async fn redirects_lead_only_to_allowed_addresses() {
        let t = Try::new().await;
        t.server
            .raw(NEWER, "302 Found\r\nlocation: /moved\r\ncontent-length: 0", b"");
        t.server.file("/moved", PROGRAM);
        t.look().await.unwrap().unwrap();
        // Here the same server under a name that a real Alan would refuse as well
        let port = t.source.list.port().unwrap();
        let elsewhere = format!("302 Found\r\nlocation: http://localhost:{port}/other\r\ncontent-length: 0");
        t.server.raw(NEWER, &elsewhere, b"");
        t.server.file("/other", PROGRAM);
        assert!(t.look().await.is_err());
        assert!(!t.server.was_asked("/other"));

        let allowed = |address| is_allowed(&Url::parse(address).unwrap());
        assert!(allowed("https://example.com/updates.json"));
        for wrong in [
            "http://example.com/",
            "ftp://example.com/",
            "file:///C:/updates.json",
        ] {
            assert!(!allowed(wrong), "{wrong}");
            assert!(Source::new(wrong, &t.key.pk.to_base64(), "0.3.3").is_none());
        }
    }

    #[tokio::test]
    async fn a_file_that_was_swapped_never_runs() {
        let t = Try::new().await;
        let ready = t.look().await.unwrap().unwrap();
        let own = t.dir.path().join("for administrators");

        let taken = t.source.take(&ready.file, &own).unwrap();
        // Too late: the copy is what runs
        std::fs::write(&ready.file, "MZ something evil").unwrap();
        assert_eq!(std::fs::read(&taken).unwrap(), PROGRAM);

        // In time: nothing is copied, and what was there before stays
        assert!(t.source.take(&ready.file, &own).is_err());
        assert_eq!(std::fs::read(&taken).unwrap(), PROGRAM);
        assert_eq!(t.source.kept(&t.folder()), None);

        // An older one with its own genuine signature
        std::fs::write(&ready.file, "old").unwrap();
        std::fs::write(signature_of(&ready.file), sign(&t.key, b"old", &comment("0.2.0"))).unwrap();
        assert!(t.source.take(&ready.file, &own).is_err());
        assert!(t.source.take(Path::new("nothing.exe"), &own).is_err());
    }

    #[tokio::test]
    async fn the_window_hears_of_a_version_and_can_ask_for_a_look() {
        let t = Try::new().await;
        t.server.file(LIST, b"{}");
        let updates = Arc::new(Updates {
            folder: t.folder(),
            source: Some(t.source),
            ready: watch::Sender::new(None),
            wake: Notify::new(),
        });
        let own = updates.clone();
        tokio::spawn(async move { own.watch().await });
        let mut ready = updates.ready.subscribe();
        while !t.server.was_asked(LIST) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let since = std::time::Instant::now();
        t.server.list("0.4.0", &sign(&t.key, PROGRAM, &comment("0.4.0")));
        updates.wake.notify_one();
        let version = ready
            .wait_for(Option::is_some)
            .await
            .unwrap()
            .clone()
            .unwrap()
            .version;
        assert_eq!(version, Version::new(0, 4, 0));
        assert!(since.elapsed() >= PAUSE / 2, "{:?}", since.elapsed());
    }

    #[test]
    fn a_build_without_a_key_or_an_address_has_no_updates() {
        assert_eq!(
            Source::built_in().is_some(),
            super::LIST.is_some() && KEY.is_some()
        );
        assert!(Source::new("https://example.com/updates.json", "", "0.3.3").is_none());
        assert!(Source::new("", &new_key().pk.to_base64(), "0.3.3").is_none());
    }

    #[test]
    fn a_path_with_spaces_is_one_argument() {
        let file = Path::new(r"C:\Users\A friend\Alan_0.4.0_x64-setup.exe");
        assert_eq!(
            arguments(file),
            r#"install-update "C:\Users\A friend\Alan_0.4.0_x64-setup.exe""#
        );
        // Not this start
        assert_eq!(with_admin_rights(), None);
    }

    /// What `installer/release.ps1` made. `installer/test-release.ps1` starts this and serves nothing.
    #[test]
    #[ignore = "needs the files of installer/test-release.ps1"]
    fn the_release_tool_makes_what_alan_accepts() {
        let folder = PathBuf::from(std::env::var_os("ALAN_TEST_RELEASE").unwrap());
        let key = std::env::var("ALAN_TEST_KEY").unwrap();
        let source = Source::new("https://example.com/updates.json", &key, "0.0.1").unwrap();
        let list: List =
            serde_json::from_slice(&std::fs::read(folder.join("updates.json")).unwrap()).unwrap();
        let installer = std::fs::read(folder.join(installer_name(&list.version))).unwrap();
        let version = source.check(&installer, &list.signatures[SYSTEM]).unwrap();
        assert_eq!(version, list.version);
    }
}
