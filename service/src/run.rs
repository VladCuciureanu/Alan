//! The service: the part with rights, and the internet part that it starts, for as long as somebody uses them.

use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    os::windows::io::{AsRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};

use alan_net::{adapter, firewall::Firewall, names::SystemNames, pipe, vault::LocalVault};
use anyhow::{Context, Result, bail};
use tokio::{
    net::windows::named_pipe::{NamedPipeServer, ServerOptions},
    sync::watch,
    time::timeout,
};
use tracing::info;
use windows::Win32::Foundation::HANDLE;

use crate::{
    calls, channel,
    client::is_admin,
    clients::Windows,
    firewall::WindowsFirewall,
    folder,
    guard::{Ask, Grants, Guard},
    keys::ProtectedKeys,
    names::Nrpt,
    sandbox::{Account, spawn},
    win::{Rights, active_user},
};

/// Address of the control service, the public Alan key and the public address key, fixed when this is built.
const CONTROL: Option<&str> = option_env!("ALAN_CONTROL");
const ALAN: Option<&str> = option_env!("ALAN_PUBLIC_KEY");
const ADDRESS_KEY: Option<&str> = option_env!("ALAN_ADDRESS_KEY");
/// Without a client the service ends after this time.
const UNUSED: Duration = Duration::from_secs(10);
const LOOK: Duration = Duration::from_secs(2);
/// For the internet part, to switch off and say goodbye.
const GOODBYE: Duration = Duration::from_secs(8);
const MAX_LOG: u64 = 1024 * 1024;
const MAX_LINE: u64 = 4096;

/// What a crash, a kill or a power cut may have left behind.
pub fn clean() {
    Nrpt.clear();
    WindowsFirewall.clear();
}

/// How the service differs from a run for tests.
struct Setup<'a> {
    folder: &'a Path,
    /// Address of the control service, the public Alan key and the public address key.
    network: [&'a str; 3],
    names: Box<dyn SystemNames>,
    firewall: Box<dyn Firewall>,
    account: Account,
    pipe: &'a str,
    /// To the pipe, in SDDL.
    rights: &'a str,
    /// Gets what the internet part says.
    log: Box<dyn Write + Send>,
}

/// Runs until `stop` is true, nobody is connected any more, or somebody else sits at this computer.
pub fn service(stop: watch::Receiver<bool>) -> Result<()> {
    clean();
    let folder = folder::path()?;
    folder::prepare(&folder, &folder::SYSTEM)?;
    let log = log_to(folder.join("service.log"))?;
    let user = active_user().context("nobody is signed in")?;
    let other_user = async {
        loop {
            tokio::time::sleep(LOOK).await;
            // At the sign-in screen nobody is active, and nothing changes yet.
            if active_user().is_some_and(|now| now != user) {
                return;
            }
        }
    };
    let setup = Setup {
        // Each Windows account has its own identity and rooms.
        folder: &folder.join(&user),
        network: [
            CONTROL.context("built without ALAN_CONTROL")?,
            ALAN.context("built without ALAN_PUBLIC_KEY")?,
            ADDRESS_KEY.context("built without ALAN_ADDRESS_KEY")?,
        ],
        names: Box::new(Nrpt),
        firewall: Box::new(WindowsFirewall),
        account: Account::LocalService,
        pipe: pipe::DEFAULT_PATH,
        rights: &pipe_rights("BA", &user),
        log: Box::new(log),
    };
    let result = block_on(serve(setup, is_admin, stop, other_user));
    if let Err(e) = &result {
        tracing::error!("{e:#}");
    }
    result
}

/// Reads from the environment ALAN_ADDRESS_KEY (else the one of harness/worker.mjs), and ALAN_ALL_ARE_ADMINS=1.
#[cfg(debug_assertions)]
pub fn console(state: &str, pipe: &str, control: &str, alan: &str) -> Result<()> {
    use alan_net::{firewall::NoFirewall, names::NoSystemNames};
    const TEST_KEY: &str = "48075a597e721a156e2e0799de5cc0c5324dc6e7eaf1cdd46250868ec53215dd";
    let address_key = std::env::var("ALAN_ADDRESS_KEY").unwrap_or(TEST_KEY.into());
    let all_are_admins = std::env::var("ALAN_ALL_ARE_ADMINS").is_ok_and(|v| v == "1");
    tracing_subscriber::fmt()
        .with_env_filter(filter())
        .with_writer(std::io::stderr)
        .init();
    let me = crate::win::this_user()?;
    let setup = Setup {
        folder: Path::new(state),
        network: [control, alan, &address_key],
        names: Box::new(NoSystemNames),
        firewall: Box::new(NoFirewall),
        account: Account::ThisUser,
        pipe,
        // Here the user is also the one who runs the service, and adds the ends.
        rights: &format!("{}(A;;GA;;;{me})", pipe_rights(&me, &me)),
        log: Box::new(std::io::stderr()),
    };
    let (_stop, never) = watch::channel(false);
    let is_admin = move |end: &NamedPipeServer| all_are_admins || is_admin(end);
    block_on(serve(setup, is_admin, never, std::future::pending()))
}

pub fn block_on(work: impl Future<Output = Result<()>>) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let result = runtime.block_on(work);
    runtime.shutdown_timeout(Duration::from_secs(1));
    result
}

/// Full access for SYSTEM and administrators. `user` may read and write, but not add an end to the pipe (4): a program
/// with that right could answer in our place. Nobody comes in over the network.
fn pipe_rights(owner: &str, user: &str) -> String {
    format!("O:{owner}D:P(D;;GA;;;NU)(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x12019b;;;{user})")
}

async fn serve(
    setup: Setup<'_>,
    is_admin: impl Fn(&NamedPipeServer) -> bool,
    mut stop: watch::Receiver<bool>,
    other_user: impl Future<Output = ()>,
) -> Result<()> {
    let (calls, their_calls) = channel::pair().await?;
    let (windows, their_windows) = channel::pair().await?;
    let (said, their_log) = std::io::pipe()?;
    let their_log = OwnedHandle::from(their_log);
    let grants = Grants::default();
    let child = Arc::new(OnceLock::new());
    let guard = Arc::new(Guard {
        vault: LocalVault::open(setup.folder, Arc::new(ProtectedKeys(setup.folder.into())))?,
        adapter: Box::new(adapter::open),
        names: setup.names,
        firewall: setup.firewall,
        grants: grants.clone(),
        child: child.clone(),
        carrying: Default::default(),
        runtime: tokio::runtime::Handle::current(),
    });

    let inherit = [their_calls.0, their_windows.0, HANDLE(their_log.as_raw_handle())];
    let numbers = inherit.map(|h| (h.0 as usize).to_string());
    let mut args = vec!["network"];
    args.extend(numbers.iter().map(String::as_str));
    args.extend(setup.network);
    let started = spawn(setup.account, &args, &inherit)?;
    // Only the other process has them now, so they end with it.
    drop((their_calls, their_windows, their_log));
    let child = child.get_or_init(|| started);
    std::thread::spawn(move || write_down(said, setup.log));

    let answering = calls::answer(calls, move |ask: Ask| guard.answer(ask));
    let mut answering = tokio::spawn(answering);
    let (windows, carrying) = Windows::new(windows);
    let carrying = tokio::spawn(carrying);

    let rights = Rights::parse(setup.rights)?;
    let create = |options: &ServerOptions| {
        let mut attributes = rights.attributes();
        // SAFETY: valid for the whole call.
        unsafe { options.create_with_security_attributes_raw(setup.pipe, (&raw mut attributes).cast()) }
    };
    let serve = |stream, admin| {
        let (windows, seen) = (windows.clone(), grants.reader(admin));
        async move { windows.serve(stream, admin, seen).await }
    };
    let count = watch::Sender::new(0);
    let result = tokio::select! {
        result = pipe::listen_with(setup.pipe, create, is_admin, &count, serve) => result.context("the pipe"),
        code = child.wait() => bail!("the internet part ended by itself ({code:#x})"),
        result = &mut answering => bail!("the internet part broke the rules: {result:?}"),
        () = unused(count.subscribe()) => { info!("nobody is connected: the service ends"); Ok(()) }
        () = other_user => { info!("somebody else uses this computer now: the service ends"); Ok(()) }
        _ = stop.wait_for(|stop| *stop) => { info!("Windows ends the service"); Ok(()) }
    };
    // That tells it to end. Until then it still gets answers, for taking its rules back.
    carrying.abort();
    if timeout(GOODBYE, child.wait()).await.is_err() {
        tracing::warn!("the internet part did not end by itself");
        child.kill();
        child.wait().await;
    }
    result
}

async fn unused(mut clients: watch::Receiver<usize>) {
    loop {
        let _ = clients.wait_for(|n| *n == 0).await;
        if timeout(UNUSED, clients.wait_for(|n| *n > 0)).await.is_err() {
            return;
        }
    }
}

pub fn filter() -> &'static str {
    "error,alan_net=info,alan_service=info"
}

/// The log of the last run stays when the file becomes too long.
fn log_to(path: PathBuf) -> Result<File> {
    if path.metadata().is_ok_and(|m| m.len() > MAX_LOG) {
        let _ = std::fs::rename(&path, path.with_extension("old.log"));
    }
    let file = std::fs::OpenOptions::new().create(true).append(true).open(&path);
    let file = file.with_context(|| format!("cannot write {}", path.display()))?;
    let other = file.try_clone()?;
    tracing_subscriber::fmt()
        .with_env_filter(filter())
        .with_ansi(false)
        .with_writer(std::sync::Mutex::new(file))
        .init();
    Ok(other)
}

/// Line by line, marked as the internet part's. It cannot fill the disk, and has to be read to its end in any case: it
/// would wait otherwise.
fn write_down(said: impl Read, mut log: impl Write) {
    let (mut said, mut left) = (BufReader::new(said), MAX_LOG);
    loop {
        let mut line = Vec::new();
        match (&mut said).take(MAX_LINE).read_until(b'\n', &mut line) {
            Ok(n) if n > 0 => {}
            _ => return,
        }
        let text = String::from_utf8_lossy(&line);
        let text: String = text.trim_end().chars().filter(|c| !c.is_control()).collect();
        if left > 0 {
            left = left.saturating_sub(line.len() as u64);
            let _ = writeln!(log, "[internet] {text}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the service makes it, except that this user is the owner: the owner has no rights of his own to the data.
    #[tokio::test]
    async fn its_user_may_use_the_pipe_but_not_add_an_end() {
        use std::os::windows::fs::OpenOptionsExt;
        let me = crate::win::this_user().unwrap();
        let path = format!(r"\\.\pipe\alan-test-ends-{}", std::process::id());
        let rights = Rights::parse(&pipe_rights(&me, &me)).unwrap();
        let mut attributes = rights.attributes();
        let mut options = ServerOptions::new();
        // SAFETY: valid for the whole call.
        let _first = unsafe {
            options
                .first_pipe_instance(true)
                .create_with_security_attributes_raw(&path, (&raw mut attributes).cast())
        }
        .unwrap();
        let another = ServerOptions::new().create(&path);
        assert_eq!(another.unwrap_err().raw_os_error(), Some(5));
        let mut open = std::fs::OpenOptions::new();
        open.access_mode(0x12_019b).open(&path).unwrap();
    }

    #[test]
    fn the_internet_part_cannot_forge_or_flood_the_log() {
        let mut log = Vec::new();
        write_down(&b"one\r\x1b[2J\n\xff\n"[..], &mut log);
        assert_eq!(log, "[internet] one[2J\n[internet] \u{fffd}\n".as_bytes());
        log.clear();
        write_down(&vec![b'a'; 3 * MAX_LOG as usize][..], &mut log);
        assert!(log.len() < 2 * MAX_LOG as usize);
    }
}
