//! The command line, for servers, tests and the owner. Friends use the app.

use std::{
    net::{Ipv4Addr, SocketAddrV4},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use alan_core::{Id, documents::ShortName, filter::Port, text};
use alan_net::{
    adapter,
    book::Hosting,
    commands::{OURSELVES, Request},
    daemon::{Daemon, External, Options},
    firewall::NoFirewall,
    gateway::{Forward, forward, parse_port},
    names::SystemNames,
    pipe,
    serve::{self, For},
    store::KeyFiles,
    vault::{LocalVault, RegistryChange, Vault},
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

/// The public Alan key that this program was built for.
const BUILT_FOR: Option<&str> = option_env!("ALAN_PUBLIC_KEY");
/// And the public half of the control service's address key.
const ADDRESS_KEY: Option<&str> = option_env!("ALAN_ADDRESS_KEY");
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
        /// Everybody who can open the socket may use the Alan key, for tests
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
        /// Ports of another container: <proto>:<port>=<host>:<port>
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
    /// Prints this device's id, for example for the control service's ADMIN_IDS
    Id {
        #[arg(long)]
        state: PathBuf,
    },
    /// The owner's key, which decides who may create rooms
    #[command(subcommand)]
    AlanKey(AlanKey),
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)]
enum AlanKey {
    /// Creates the key if there is none, and prints its public half
    Create {
        #[arg(long)]
        state: PathBuf,
    },
    /// Creates the control service's address key, and prints its public half. The file is for `wrangler secret put`
    Address {
        #[arg(long)]
        file: PathBuf,
    },
    /// Signs the next registry and publishes it. Without changes, publishes the first one
    Publish {
        #[command(flatten)]
        device: Device,
        /// May create rooms
        #[arg(long)]
        creator: Vec<Id>,
        /// May no longer create rooms
        #[arg(long)]
        no_creator: Vec<Id>,
        #[arg(long)]
        ban: Vec<Id>,
        #[arg(long)]
        unban: Vec<Id>,
        /// Short name <name>.alan: <name>=<device id>/<room id>, or <name>= to take it away
        #[arg(long)]
        name: Vec<String>,
    },
}

#[derive(Args)]
struct Device {
    /// Folder for keys and rooms
    #[arg(long)]
    state: PathBuf,
    /// Address of the control service
    #[arg(long, env = "ALAN_CONTROL")]
    control: String,
    /// The public Alan key, where the program has none built in
    #[arg(long, env = "ALAN_KEY")]
    alan: Option<Id>,
    /// The public address key, where the program has none built in
    #[arg(long, env = "ALAN_ADDRESS_KEY")]
    address_key: Option<Id>,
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

fn options(device: Device, port: Option<PortOptions>, persistent: bool) -> Result<Options> {
    let built_in = |key: Option<&str>| key.map(str::parse::<Id>).transpose();
    let vault = vault(&device.state)?;
    let alan = match device.alan.or(built_in(BUILT_FOR)?) {
        Some(alan) => Some(alan),
        None => vault.alan_id()?,
    };
    Ok(Options {
        vault: Arc::new(vault),
        control: device.control,
        alan,
        address_key: device.address_key.or(built_in(ADDRESS_KEY)?),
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
    Box::new(alan_net::names::NoSystemNames)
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
            let daemon = Daemon::new(options(device, Some(port), on)?)?;
            daemon.start();
            let switching_on = async {
                if on {
                    until_done("switching on", || daemon.on(None)).await;
                }
                std::future::pending::<()>().await
            };
            tokio::select! {
                result = pipe::listen(&daemon, &socket, all_are_admins) => result?,
                () = switching_on => {}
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
            let mut options = options(device, Some(port), true)?;
            if let Some(file) = address_file {
                options.adapter = Box::new(move |_, ip| adapter::open_existing(&file, ip));
            }
            let daemon = Daemon::new(options)?;
            gateway(&daemon, &join, name, host, forward, label).await
        }
        Command::Relay { device, join, port } => relay(options(device, None, true)?, &join, port).await,
        Command::Id { state } => {
            println!("{}", vault(&state)?.load()?.device.id());
            Ok(())
        }
        Command::AlanKey(AlanKey::Create { state }) => {
            println!("{}", vault(&state)?.create_alan_key()?);
            Ok(())
        }
        Command::AlanKey(AlanKey::Address { file }) => {
            println!("{}", alan_net::store::create_key_file(&file)?.id());
            Ok(())
        }
        Command::AlanKey(AlanKey::Publish {
            device,
            creator,
            no_creator,
            ban,
            unban,
            name,
        }) => {
            let names = name.iter().map(|n| short_name(n)).collect::<Result<Vec<_>>>()?;
            let daemon = Daemon::new(options(device, None, false)?)?;
            let creators = |ids: Vec<Id>, allowed| {
                ids.into_iter()
                    .map(move |device| RegistryChange::Creator { device, allowed })
            };
            let bans = |ids: Vec<Id>, banned| {
                ids.into_iter()
                    .map(move |device| RegistryChange::Ban { device, banned })
            };
            let names = names
                .into_iter()
                .map(|(name, to)| RegistryChange::Name { name, to });
            let changes: Vec<RegistryChange> = creators(no_creator, false)
                .chain(creators(creator, true))
                .chain(bans(unban, false))
                .chain(bans(ban, true))
                .chain(names)
                .collect();
            ensure!(!changes.is_empty(), "nothing to change");
            for change in &changes {
                daemon.change_registry(change).await?;
            }
            println!("published");
            Ok(())
        }
    }
}

fn short_name(text: &str) -> Result<(String, Option<ShortName>)> {
    let wrong = "--name is <name>=<device id>/<room id>, or <name>=";
    let (name, to) = text.split_once('=').context(wrong)?;
    text::check_name(name)?;
    if to.is_empty() {
        return Ok((name.into(), None));
    }
    let (id, room) = to.split_once('/').context(wrong)?;
    let to = ShortName {
        id: id.parse().context(wrong)?,
        room: room.parse().context(wrong)?,
    };
    Ok((name.into(), Some(to)))
}

/// Repeats what the control service may not be able to do yet.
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

async fn gateway(
    daemon: &Daemon,
    codes: &[String],
    name: Option<String>,
    mut ports: Vec<Port>,
    forwards: Vec<Forward>,
    label: String,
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
        let of_room = |room| Hosting {
            room,
            label: label.clone(),
            ports: ports.clone(),
        };
        let hosting: Vec<Hosting> = book.room_ids().into_iter().map(of_room).collect();
        book.change_hosting(|all| *all = hosting)?;
        until_done("switching on", || daemon.on(None)).await;

        let mut power = daemon.power();
        loop {
            power.wait_for(|p| *p == "on").await?;
            let ip = book.ip().context("no address")?;
            let mut running = tokio::task::JoinSet::new();
            for rule in forwards.clone() {
                running.spawn(async move { forward(&rule, ip, Some(adapter::NAME)).await });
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
                    .write_all(format!("{}\n", json!({"id": 2, "do": "hello", "protocol": 1})).as_bytes())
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
