//! The command line, for servers, tests and the owner. Friends use the app.

use std::{
    net::{Ipv4Addr, SocketAddrV4},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use alan_core::{Id, addresses, filter::Port};
use alan_net::{
    adapter,
    book::Hosting,
    commands::{OURSELVES, Request},
    daemon::{Daemon, External, Options},
    firewall::NoFirewall,
    gateway::{Forward, forward, parse_port},
    https::{AuthorityFiles, Site},
    names::{NoSystemNames, SystemNames},
    node::Https,
    pipe,
    serve::{self, For},
    store::{KeyFiles, KeyStore},
    util::new_secret,
    vault::{DEVICE, LocalVault, Vault},
};
use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use iroh::{Endpoint, endpoint::presets};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    sync::watch,
};
use tracing::{info, warn};
use uuid::Uuid;

const AGAIN: Duration = Duration::from_secs(10);

#[derive(Parser)]
#[command(name = "alan", version, about = "A private network for friends")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Waits for the app or `ctl`, and runs the network while they want it
    Daemon {
        #[command(flatten)]
        device: Device,
        #[command(flatten)]
        port: PortOptions,
        #[arg(long, default_value = pipe::DEFAULT_PATH)]
        socket: String,
        /// Switches on at once and stays on without an app
        #[arg(long)]
        on: bool,
        /// Everybody who can open the socket may use owner keys, for tests
        #[cfg(debug_assertions)]
        #[arg(long)]
        all_are_admins: bool,
    },
    /// Sends one request to a daemon, such as '{"do":"on"}', and prints the answer
    Ctl {
        request: String,
        #[arg(long, default_value = pipe::DEFAULT_PATH)]
        socket: String,
        /// Stays connected and prints events; after "on", closing switches off
        #[arg(long)]
        hold: bool,
    },
    /// Brings game servers into a room, without an app
    Gateway {
        #[command(flatten)]
        device: Device,
        #[command(flatten)]
        port: PortOptions,
        /// Invite link or code. Needed once for each room
        #[arg(long, env = "ALAN_JOIN", hide_env_values = true)]
        join: Vec<String>,
        /// How the members see this device
        #[arg(long)]
        name: Option<String>,
        /// Ports of programs in this container: tcp:<port>, udp:<port>, ping
        #[arg(long, value_delimiter = ',', value_parser = parse_port)]
        host: Vec<Port>,
        /// Ports of another container: <proto>:<port>=<host>:<port>. With https as protocol, the gateway speaks TLS with
        /// the players, whose own PCs certify it, and plain HTTP with the container
        #[arg(long, value_delimiter = ',')]
        forward: Vec<Forward>,
        #[arg(long, default_value = "game server")]
        label: String,
        /// The adapter exists already: writes the address it needs into this file, and configures nothing
        #[arg(long)]
        address_file: Option<PathBuf>,
    },
    /// Relays for all members of the rooms that this device is in
    Relay {
        #[command(flatten)]
        device: Device,
        #[arg(long, env = "ALAN_JOIN", hide_env_values = true)]
        join: Vec<String>,
        /// TCP
        #[arg(long, default_value_t = serve::PORT)]
        port: u16,
    },
    /// Prints this device's id
    Id {
        #[arg(long)]
        state: PathBuf,
    },
    /// Makes the key of a new device that will have this address, for a game that has it built in
    KeyFor {
        address: Ipv4Addr,
        #[arg(long)]
        state: PathBuf,
    },
}

#[derive(Args)]
struct Device {
    /// Folder for keys and rooms
    #[arg(long)]
    state: PathBuf,
    /// Address of a front desk on this PC, for tests: without it, no code may lead to one. Others come from codes alone
    #[arg(long, env = "ALAN_CONTROL")]
    control: Option<String>,
}

#[derive(Args)]
struct PortOptions {
    /// UDP port; any if left out
    #[arg(long, default_value_t = 0)]
    port: u16,
    /// Addresses under which others reach --port, through a router or on this PC, separated by commas: auto, <ip>,
    /// <ip>:<port>, or file:<path> for one that alan-port writes there
    #[arg(long, value_delimiter = ',')]
    external: Vec<String>,
}

impl PortOptions {
    fn external(&self) -> Result<Vec<External>> {
        self.external.iter().map(|text| self.address(text)).collect()
    }

    fn address(&self, text: &str) -> Result<External> {
        if let Some(file) = text.strip_prefix("file:") {
            ensure!(!file.is_empty(), "--external file: needs a path");
            return Ok(External::File(file.into()));
        }
        let (ip, port) = match text.split_once(':') {
            Some((ip, port)) => (ip, port.parse().context("--external has a wrong port")?),
            None => (text, self.port),
        };
        ensure!(port != 0, "--external needs a port: add --port");
        if ip == "auto" {
            return Ok(External::Public(port));
        }
        let ip: Ipv4Addr = ip
            .parse()
            .context("--external takes auto, file: or an IPv4 address")?;
        Ok(External::At(SocketAddrV4::new(ip, port)))
    }
}

fn vault(state: &std::path::Path) -> Result<LocalVault> {
    Ok(LocalVault::open(state, Arc::new(KeyFiles(state.into())))?)
}

fn options(device: Device, port: Option<PortOptions>, persistent: bool, https: Https) -> Result<Options> {
    let vault = vault(&device.state)?;
    Ok(Options {
        vault: Arc::new(vault),
        // Compose files pass on what is not set as an empty text.
        desk: device.control.filter(|address| !address.is_empty()),
        external: port
            .as_ref()
            .map(PortOptions::external)
            .transpose()?
            .unwrap_or_default(),
        port: port.map_or(0, |p| p.port),
        endpoint: Box::new(|| Endpoint::builder(presets::N0)),
        relays: true,
        adapter: Box::new(adapter::open),
        names: system_names(),
        firewall: Box::new(NoFirewall),
        https,
        persistent,
    })
}

#[cfg(target_os = "linux")]
fn system_names() -> Box<dyn SystemNames> {
    use alan_net::names::{ResolvConf, Resolvectl};
    if std::path::Path::new("/run/systemd/resolve").is_dir() {
        return Box::new(Resolvectl);
    }
    Box::new(ResolvConf("/etc/resolv.conf".into()))
}

#[cfg(not(target_os = "linux"))]
fn system_names() -> Box<dyn SystemNames> {
    Box::new(NoSystemNames)
}

#[tokio::main]
async fn main() -> Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env();
    tracing_subscriber::fmt()
        .with_env_filter(filter.unwrap_or_else(|_| "error,alan_net=info,alan=info".into()))
        .with_writer(std::io::stderr)
        .with_target(false)
        .init();
    match Cli::parse().command {
        Command::Daemon {
            device,
            port,
            socket,
            on,
            #[cfg(debug_assertions)]
            all_are_admins,
        } => {
            #[cfg(not(debug_assertions))]
            let all_are_admins = false;
            let https = Https {
                certifier: Some(Arc::new(AuthorityFiles::new(device.state.clone()))),
                site: None,
            };
            let daemon = Daemon::new(options(device, Some(port), on, https)?)?;
            daemon.start();
            let switching_on = async {
                if on {
                    daemon.on(None)?;
                }
                std::future::pending::<Result<()>>().await
            };
            tokio::select! {
                result = pipe::listen(&daemon, &socket, all_are_admins) => result?,
                result = switching_on => result?,
                () = stop_signal() => {}
            }
            daemon.stop().await;
            #[cfg(unix)]
            let _ = std::fs::remove_file(&socket);
            Ok(())
        }
        Command::Ctl {
            request,
            socket,
            hold,
        } => ctl(&request, &socket, hold).await,
        Command::Gateway {
            device,
            port,
            join,
            name,
            host,
            forward,
            label,
            address_file,
        } => {
            let site = forward.iter().any(|f| f.https).then(Site::new).transpose()?;
            let https = Https {
                certifier: None,
                site: site.clone(),
            };
            let mut options = options(device, Some(port), true, https)?;
            // It looks nobody up, and its resolv.conf may be read-only.
            options.names = Box::new(NoSystemNames);
            if let Some(file) = address_file {
                options.adapter = Box::new(move |_, ip| adapter::open_existing(&file, ip));
            }
            let daemon = Daemon::new(options)?;
            gateway(&daemon, &join, name, host, forward, label, site).await
        }
        Command::Relay { device, join, port } => {
            relay(options(device, None, true, Https::default())?, &join, port).await
        }
        Command::Id { state } => {
            println!("{}", vault(&state)?.load()?.device.id());
            Ok(())
        }
        Command::KeyFor { address, state } => {
            println!("{}", key_for(address, &KeyFiles(state))?);
            Ok(())
        }
    }
}

/// Tries new keys until one leads to the address, about 64,516 of them.
fn key_for(address: Ipv4Addr, keys: &dyn KeyStore) -> Result<Id> {
    let [a, b, c, d] = address.octets();
    ensure!(
        [a, b] == [10, 213] && [c, d].iter().all(|part| (1..=254).contains(part)),
        "no device can have the address {address}"
    );
    ensure!(keys.read(DEVICE)?.is_none(), "there is a key already");
    let key = std::iter::repeat_with(new_secret)
        .find(|key| addresses::home(&key.id()) == address)
        .expect("it never ends");
    keys.write(DEVICE, &key)?;
    Ok(key.id())
}

/// Repeats what the front desk may not be able to do yet.
async fn until_done<T, E: std::fmt::Display>(what: &str, task: impl AsyncFn() -> Result<T, E>) -> T {
    loop {
        match task().await {
            Ok(value) => return value,
            Err(e) => warn!("{what}: {e}"),
        }
        tokio::time::sleep(AGAIN).await;
    }
}

/// Joins the rooms of codes that were not used yet.
async fn join_all(daemon: &Daemon, codes: &[String]) -> Result<()> {
    for code in codes.iter().filter(|c| !c.is_empty()) {
        let room = alan_core::code::InviteCode::parse(code)?.room;
        let book = daemon.book().context("the stored identity is damaged")?;
        if !book.room_ids().contains(&room) {
            until_done("joining", || daemon.join(code)).await;
            info!("joined");
        }
    }
    Ok(())
}

/// The same after a restart, and another one for each gateway and room.
fn hosted_in(me: &Id, room: &Id) -> Uuid {
    let mixed = std::array::from_fn(|n| me.as_bytes()[n] ^ room.as_bytes()[n]);
    uuid::Builder::from_random_bytes(mixed).into_uuid()
}

async fn gateway(
    daemon: &Daemon,
    codes: &[String],
    name: Option<String>,
    mut ports: Vec<Port>,
    forwards: Vec<Forward>,
    label: String,
    site: Option<Arc<Site>>,
) -> Result<()> {
    let keeper = daemon.keeper()?;
    keeper.book.change_settings(|s| s.machine = true)?;
    daemon.start();
    if let Some(name) = name {
        daemon.handle(Request::SetName { name }, OURSELVES).await?;
    }
    let work = async {
        join_all(daemon, codes).await?;
        let book = daemon.book().context("the stored identity is damaged")?;
        ensure!(!book.room_ids().is_empty(), "in no room yet: --join is needed");
        ports.extend(forwards.iter().map(|f| f.port));
        let of_room = |room: Id| Hosting {
            id: hosted_in(&book.me, &room),
            room,
            label: label.clone(),
            ports: ports.clone(),
        };
        let hosting: Vec<Hosting> = book.room_ids().into_iter().map(of_room).collect();
        book.change_hosting(|all| *all = hosting)?;
        daemon.on(None)?;

        let (mut power, ip) = (daemon.power(), book.ip());
        loop {
            power.wait_for(|p| *p == "on").await?;
            let mut running = tokio::task::JoinSet::new();
            for rule in forwards.clone() {
                let site = site.clone().map(|site| (site, book.clone()));
                running.spawn(async move { forward(&rule, ip, Some(adapter::NAME), site).await });
            }
            tokio::select! {
                Some(Ok(Err(e))) = running.join_next() => {
                    warn!("{e:#}");
                    tokio::time::sleep(AGAIN).await;
                }
                _ = power.wait_for(|p| *p != "on") => {}
            }
        }
        #[allow(unreachable_code)]
        anyhow::Ok(())
    };
    let result = tokio::select! {
        result = work => result,
        () = stop_signal() => Ok(()),
    };
    daemon.stop().await;
    result
}

/// Needs neither an adapter nor the other members.
async fn relay(options: Options, codes: &[String], port: u16) -> Result<()> {
    let daemon = Daemon::new(options)?;
    let keeper = daemon.keeper()?;
    let work = async {
        join_all(&daemon, codes).await?;
        let running = watch::Sender::new(None);
        let serving = serve::serve(keeper.book.clone(), For::AllRooms, port, &running);
        tokio::select! {
            result = serving => result,
            () = keeper.follow() => Ok(()),
        }
    };
    tokio::select! {
        result = work => result,
        () = stop_signal() => Ok(()),
    }
}

async fn ctl(request: &str, socket: &str, hold: bool) -> Result<()> {
    let mut request: Value = serde_json::from_str(request).context("the request is not JSON")?;
    request["id"] = 1.into();
    let stream = pipe::connect(socket)
        .await
        .with_context(|| format!("no daemon at {socket}"))?;
    let (read, mut write) = tokio::io::split(stream);
    write.write_all(format!("{request}\n").as_bytes()).await?;
    let mut lines = BufReader::new(read).lines();
    let mut failed = None;
    while let Some(line) = lines.next_line().await? {
        println!("{line}");
        let message: Value = serde_json::from_str(&line)?;
        if message["id"] == 1 {
            failed = Some(message["ok"] != true);
            if !hold {
                break;
            }
            if request["do"] != "hello" {
                write
                    .write_all(format!("{}\n", json!({"id": 2, "do": "hello", "protocol": 2})).as_bytes())
                    .await?;
            }
        }
    }
    match failed {
        Some(false) => Ok(()),
        Some(true) => std::process::exit(1),
        None => bail!("the daemon closed the connection"),
    }
}

async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = terminate.recv() => return,
                _ = tokio::signal::ctrl_c() => return,
            }
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_for_an_address() {
        let dir = tempfile::tempdir().unwrap();
        let keys = KeyFiles(dir.path().into());
        for wrong in ["10.214.1.1", "10.213.0.1", "10.213.1.255"] {
            assert!(key_for(wrong.parse().unwrap(), &keys).is_err());
        }
        let wanted = "10.213.72.244".parse().unwrap();
        let id = key_for(wanted, &keys).unwrap();
        assert_eq!(addresses::home(&id), wanted);
        // What the gateway reads is this key, and it is never replaced.
        assert_eq!(vault(dir.path()).unwrap().load().unwrap().device.id(), id);
        assert!(key_for(wanted, &keys).is_err());
    }
}
