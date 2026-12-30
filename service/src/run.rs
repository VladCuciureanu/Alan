//! The daemon of alan-net with Windows' parts, for as long as somebody uses it.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use alan_net::{
    adapter,
    daemon::{Daemon, Options},
    firewall::Firewall,
    names::SystemNames,
    pipe,
    vault::LocalVault,
};
use anyhow::{Context, Result};
use iroh::{Endpoint, endpoint::presets};
use tokio::{net::windows::named_pipe::NamedPipeServer, sync::watch, time::timeout};
use tracing::info;

use crate::{
    client::is_admin,
    firewall::WindowsFirewall,
    folder,
    keys::ProtectedKeys,
    names::Nrpt,
    win::{Rights, active_user},
};

/// Address of the control service, the public Alan key and the public address key, fixed when this is built.
const CONTROL: Option<&str> = option_env!("ALAN_CONTROL");
const ALAN: Option<&str> = option_env!("ALAN_PUBLIC_KEY");
const ADDRESS_KEY: Option<&str> = option_env!("ALAN_ADDRESS_KEY");
/// Without a client the service ends after this time.
const UNUSED: Duration = Duration::from_secs(10);
const LOOK: Duration = Duration::from_secs(2);
const MAX_LOG: u64 = 1024 * 1024;

/// What a crash, a kill or a power cut may have left behind.
pub fn clean() {
    Nrpt.clear();
    WindowsFirewall.clear();
}

/// Runs until `stop` is true, nobody is connected any more, or somebody else sits at this computer.
pub fn service(stop: watch::Receiver<bool>) -> Result<()> {
    clean();
    let folder = folder::path()?;
    folder::prepare(&folder, &folder::SYSTEM)?;
    log_to(folder.join("service.log"))?;
    let user = active_user().context("nobody is signed in")?;
    let options = Options {
        control: CONTROL.context("built without ALAN_CONTROL")?.into(),
        alan: Some(ALAN.context("built without ALAN_PUBLIC_KEY")?.parse()?),
        address_key: Some(ADDRESS_KEY.context("built without ALAN_ADDRESS_KEY")?.parse()?),
        names: Box::new(Nrpt),
        firewall: Box::new(WindowsFirewall),
        // Each Windows account has its own identity and rooms.
        ..common(&folder.join(&user))?
    };
    let rights = pipe_rights("BA", &user);
    let other_user = async {
        loop {
            tokio::time::sleep(LOOK).await;
            // At the sign-in screen nobody is active, and nothing changes yet.
            if active_user().is_some_and(|now| now != user) {
                return;
            }
        }
    };
    let result = run(serve(
        options,
        pipe::DEFAULT_PATH,
        &rights,
        is_admin,
        stop,
        other_user,
    ));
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
    let options = Options {
        control: control.into(),
        alan: Some(alan.parse()?),
        address_key: Some(address_key.parse()?),
        names: Box::new(NoSystemNames),
        firewall: Box::new(NoFirewall),
        ..common(Path::new(state))?
    };
    let me = crate::win::this_user()?;
    // Here the user is also the one who runs the service, and adds the ends.
    let rights = format!("{}(A;;GA;;;{me})", pipe_rights(&me, &me));
    let (_stop, never) = watch::channel(false);
    let is_admin = move |end: &NamedPipeServer| all_are_admins || is_admin(end);
    run(serve(
        options,
        pipe,
        &rights,
        is_admin,
        never,
        std::future::pending(),
    ))
}

fn common(folder: &Path) -> Result<Options> {
    Ok(Options {
        vault: Arc::new(LocalVault::open(folder, Arc::new(ProtectedKeys(folder.into())))?),
        control: String::new(),
        alan: None,
        address_key: None,
        port: 0,
        external: vec![],
        endpoint: Box::new(|| Endpoint::builder(presets::N0)),
        relays: true,
        adapter: Box::new(adapter::open),
        names: Box::new(Nrpt),
        firewall: Box::new(WindowsFirewall),
        persistent: false,
    })
}

fn run(work: impl Future<Output = Result<()>>) -> Result<()> {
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
    options: Options,
    path: &str,
    rights: &str,
    is_admin: impl Fn(&NamedPipeServer) -> bool,
    mut stop: watch::Receiver<bool>,
    other_user: impl Future<Output = ()>,
) -> Result<()> {
    let rights = Rights::parse(rights)?;
    let daemon = Daemon::new(options)?;
    daemon.start();
    let clients = watch::Sender::new(0);
    let create = |options: &tokio::net::windows::named_pipe::ServerOptions| {
        let mut attributes = rights.attributes();
        // SAFETY: valid for the whole call.
        unsafe { options.create_with_security_attributes_raw(path, (&raw mut attributes).cast()) }
    };
    let serve = |stream, admin| pipe::serve_connection(daemon.clone(), stream, admin);
    let result = tokio::select! {
        result = pipe::listen_with(path, create, is_admin, &clients, serve) => result.context("the pipe"),
        () = unused(clients.subscribe()) => { info!("nobody is connected: the service ends"); Ok(()) }
        () = other_user => { info!("somebody else uses this computer now: the service ends"); Ok(()) }
        _ = stop.wait_for(|stop| *stop) => { info!("Windows ends the service"); Ok(()) }
    };
    daemon.stop().await;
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

fn filter() -> &'static str {
    "error,alan_net=info,alan_service=info"
}

/// The log of the last run stays when the file becomes too long.
fn log_to(path: PathBuf) -> Result<()> {
    if path.metadata().is_ok_and(|m| m.len() > MAX_LOG) {
        let _ = std::fs::rename(&path, path.with_extension("old.log"));
    }
    let file = std::fs::OpenOptions::new().create(true).append(true).open(&path);
    let file = file.with_context(|| format!("cannot write {}", path.display()))?;
    tracing_subscriber::fmt()
        .with_env_filter(filter())
        .with_ansi(false)
        .with_writer(std::sync::Mutex::new(file))
        .init();
    Ok(())
}

#[cfg(test)]
mod tests {
    use tokio::net::windows::named_pipe::ServerOptions;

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
}
