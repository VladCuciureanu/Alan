//! Brings a game server into a room: takes connections at this device's Alan address and passes them on to one host.
//!
//! The server sees the gateway's address, not the player's. The gateway needs a network with the game only.

use std::{
    collections::HashMap,
    fmt, io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    str::FromStr,
    sync::{Arc, Mutex},
    time::Duration,
};

use alan_core::filter::{NEVER_OPEN, Port};
use anyhow::{Context, Result, anyhow, bail, ensure};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::mpsc,
    time::timeout,
};
use tokio_rustls::TlsAcceptor;
use tracing::{debug, info, warn};

use crate::{book::Book, https::Site, util::lock};

const CONNECT: Duration = Duration::from_secs(10);
const UDP_IDLE: Duration = Duration::from_secs(120);
/// Of each forwarded port, in all and by one player.
const MAX_CONNECTIONS: usize = 512;
const MAX_PER_PLAYER: usize = 64;
const MAX_DATAGRAM: usize = 65_535;

/// `<proto>:<port>=<host>:<port>`, where `https` as protocol takes connections by TLS and passes on what is in them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forward {
    pub port: Port,
    /// A name is looked up for every connection: containers change their address.
    pub to: String,
    pub https: bool,
}

/// `tcp:<port>`, `udp:<port>` or `ping`.
pub fn parse_port(text: &str) -> Result<Port> {
    if text == "ping" {
        return Ok(Port::Ping);
    }
    let wrong = || anyhow!("{text:?} is not tcp:<port>, udp:<port> or ping");
    let (protocol, port) = text.split_once(':').ok_or_else(wrong)?;
    let port: u16 = port.parse().ok().filter(|p| *p != 0).ok_or_else(wrong)?;
    ensure!(!NEVER_OPEN.contains(&port), "port {port} is never opened");
    match protocol {
        "tcp" => Ok(Port::Tcp(port)),
        "udp" => Ok(Port::Udp(port)),
        _ => Err(wrong()),
    }
}

impl FromStr for Forward {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        let (port, to) = text
            .split_once('=')
            .context("a forward is <proto>:<port>=<host>:<port>")?;
        let https = port.strip_prefix("https:");
        let port = match https {
            Some(number) => parse_port(&format!("tcp:{number}"))?,
            None => parse_port(port)?,
        };
        ensure!(port != Port::Ping, "a ping cannot be forwarded");
        let target = to.rsplit_once(':');
        let good =
            target.is_some_and(|(host, port)| !host.is_empty() && port.parse::<u16>().is_ok_and(|p| p != 0));
        ensure!(good, "{to:?} is not <host>:<port>");
        Ok(Forward {
            port,
            to: to.into(),
            https: https.is_some(),
        })
    }
}

impl fmt::Display for Forward {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let https = if self.https { " (https)" } else { "" };
        write!(f, "{:?}{https} to {}", self.port, self.to)
    }
}

/// How many connections each player has.
#[derive(Default)]
struct Players(Mutex<HashMap<IpAddr, usize>>);

struct Place(Arc<Players>, IpAddr);

impl Players {
    fn enter(self: &Arc<Self>, player: IpAddr) -> Option<Place> {
        let mut players = lock(&self.0);
        let all: usize = players.values().sum();
        let own = players.entry(player).or_default();
        if all >= MAX_CONNECTIONS || *own >= MAX_PER_PLAYER {
            return None;
        }
        *own += 1;
        Some(Place(self.clone(), player))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut players = lock(&self.0.0);
        if let Some(own) = players.get_mut(&self.1) {
            *own -= 1;
            if *own == 0 {
                players.remove(&self.1);
            }
        }
    }
}

/// Passes on for as long as it is polled, or until the port cannot be used. The adapter must be there.
/// `site`: needed for `https`.
pub async fn forward(
    rule: &Forward,
    ip: Ipv4Addr,
    adapter: Option<&str>,
    site: Option<(Arc<Site>, Arc<Book>)>,
) -> Result<()> {
    let site = site.filter(|_| rule.https);
    ensure!(site.is_some() == rule.https, "there is no key for {rule}");
    let result = match rule.port {
        Port::Tcp(port) => forward_tcp(ip, port, &rule.to, site).await,
        Port::Udp(port) => forward_udp(ip, port, &rule.to, adapter).await,
        Port::Ping => Ok(()),
    };
    result.with_context(|| format!("cannot forward {rule}"))
}

async fn forward_tcp(ip: Ipv4Addr, port: u16, to: &str, site: Option<(Arc<Site>, Arc<Book>)>) -> Result<()> {
    let listener = TcpListener::bind((ip, port)).await?;
    info!("forwarding TCP port {port} to {to}");
    let players = Arc::new(Players::default());
    loop {
        let (from_player, player) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(e) => {
                warn!("TCP port {port}: {e}");
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        let Some(place) = players.enter(player.ip()) else {
            continue;
        };
        let (to, site) = (to.to_string(), site.clone());
        tokio::spawn(async move {
            let result = async {
                from_player.set_nodelay(true)?;
                match site {
                    Some((site, book)) => {
                        let IpAddr::V4(ip) = player.ip() else {
                            bail!("not an address of a member");
                        };
                        let config = site.config(&book, ip).await;
                        let config = config.context("this player's Alan has certified nothing")?;
                        let taken = TlsAcceptor::from(config).accept(from_player);
                        pass_on(timeout(CONNECT, taken).await??, &to).await
                    }
                    None => pass_on(from_player, &to).await,
                }
            };
            if let Err(e) = result.await {
                debug!("connection to {to}: {e}");
            }
            drop(place);
        });
    }
}

async fn pass_on(mut player: impl AsyncRead + AsyncWrite + Unpin, to: &str) -> Result<()> {
    let mut server = timeout(CONNECT, TcpStream::connect(to)).await??;
    server.set_nodelay(true)?;
    tokio::io::copy_bidirectional(&mut player, &mut server).await?;
    Ok(())
}

/// Broadcasts reach only a socket that is not bound to one address. Bound to the adapter instead, it still sees
/// nothing from other networks.
fn udp_socket(ip: Ipv4Addr, port: u16, adapter: Option<&str>) -> io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    #[cfg(target_os = "linux")]
    let ip = match adapter {
        Some(adapter) => {
            socket.bind_device(Some(adapter.as_bytes()))?;
            Ipv4Addr::UNSPECIFIED
        }
        None => ip,
    };
    #[cfg(not(target_os = "linux"))]
    let _ = adapter;
    socket.set_nonblocking(true)?;
    socket.bind(&SocketAddr::from((ip, port)).into())?;
    UdpSocket::from_std(socket.into())
}

async fn forward_udp(ip: Ipv4Addr, port: u16, to: &str, adapter: Option<&str>) -> Result<()> {
    let socket = Arc::new(udp_socket(ip, port, adapter)?);
    info!("forwarding UDP port {port} to {to}");
    let players = Arc::new(Players::default());
    let mut clients: HashMap<SocketAddr, mpsc::Sender<Vec<u8>>> = HashMap::new();
    let mut buffer = vec![0; MAX_DATAGRAM];
    loop {
        let (length, client) = match socket.recv_from(&mut buffer).await {
            Ok(received) => received,
            // Windows reports here that somebody did not take our answer.
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => continue,
            Err(e) => return Err(e.into()),
        };
        let datagram = buffer[..length].to_vec();
        clients.retain(|_, sender| !sender.is_closed());
        if let Some(sender) = clients.get(&client) {
            // A full queue loses a datagram, as networks do.
            let _ = sender.try_send(datagram);
            continue;
        }
        let Some(place) = players.enter(client.ip()) else {
            continue;
        };
        let (sender, datagrams) = mpsc::channel(64);
        let _ = sender.try_send(datagram);
        clients.insert(client, sender);
        let (socket, to) = (socket.clone(), to.to_string());
        tokio::spawn(async move {
            if let Err(e) = serve_client(&socket, client, datagrams, &to).await {
                debug!("datagrams to {to}: {e}");
            }
            drop(place);
        });
    }
}

/// Has a socket of its own for each client, so that the server can tell them apart.
async fn serve_client(
    players: &UdpSocket,
    client: SocketAddr,
    mut datagrams: mpsc::Receiver<Vec<u8>>,
    to: &str,
) -> io::Result<()> {
    let server = tokio::net::lookup_host(to).await?.find(SocketAddr::is_ipv4);
    let server = server.ok_or(io::ErrorKind::NotFound)?;
    let upstream = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    upstream.connect(server).await?;
    let mut buffer = vec![0; MAX_DATAGRAM];
    loop {
        tokio::select! {
            datagram = datagrams.recv() => match datagram {
                Some(datagram) => match upstream.send(&datagram).await {
                    // The server has another address by now, which the next datagram looks up.
                    Err(e) if is_gone(&e) => return Err(e),
                    // It may be about to start.
                    _ => {}
                },
                None => return Ok(()),
            },
            answer = upstream.recv(&mut buffer) => match answer {
                Ok(length) => drop(players.send_to(&buffer[..length], client).await?),
                Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {}
                Err(e) => return Err(e),
            },
            () = tokio::time::sleep(UDP_IDLE) => return Ok(()),
        }
    }
}

fn is_gone(error: &io::Error) -> bool {
    use io::ErrorKind::{HostUnreachable, NetworkUnreachable, PermissionDenied};
    matches!(
        error.kind(),
        HostUnreachable | NetworkUnreachable | PermissionDenied
    )
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    const HERE: Ipv4Addr = Ipv4Addr::LOCALHOST;

    #[test]
    fn rules_are_read() {
        let rule: Forward = "udp:3979=openttd:3979".parse().unwrap();
        assert_eq!((rule.port, rule.to.as_str()), (Port::Udp(3979), "openttd:3979"));
        assert!(!rule.https);
        let rule: Forward = "https:443=127.0.0.1:8443".parse().unwrap();
        assert!(rule.https && rule.port == Port::Tcp(443));
        for bad in [
            "udp:3979",
            "udp:0=a:1",
            "tcp:445=a:445",
            "ping=a:1",
            "tcp:80=a",
            "tcp:80=:80",
            "x:80=a:80",
            "https:=a:80",
            "https:445=a:80",
        ] {
            assert!(bad.parse::<Forward>().is_err(), "{bad}");
        }
    }

    #[tokio::test]
    async fn both_protocols_go_there_and_back() {
        let tcp = TcpListener::bind((HERE, 0)).await.unwrap();
        let udp = UdpSocket::bind((HERE, 0)).await.unwrap();
        let (to_tcp, to_udp) = (tcp.local_addr().unwrap(), udp.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut stream, _) = tcp.accept().await.unwrap();
            let (mut read, mut write) = stream.split();
            tokio::io::copy(&mut read, &mut write).await.unwrap();
        });
        tokio::spawn(async move {
            let mut buffer = [0; 100];
            while let Ok((n, from)) = udp.recv_from(&mut buffer).await {
                udp.send_to(&buffer[..n], from).await.unwrap();
            }
        });
        let any = (HERE, 0);
        let free = std::net::TcpListener::bind(any)
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        // Windows reserves other ports for UDP than for TCP.
        let free_udp = std::net::UdpSocket::bind(any)
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let rules = [
            Forward {
                port: Port::Tcp(free),
                to: to_tcp.to_string(),
                https: false,
            },
            Forward {
                port: Port::Udp(free_udp),
                to: to_udp.to_string(),
                https: false,
            },
        ];
        for rule in rules {
            tokio::spawn(async move { forward(&rule, HERE, None, None).await });
        }
        tokio::time::sleep(Duration::from_millis(300)).await;

        let mut client = TcpStream::connect((HERE, free)).await.unwrap();
        client.write_all(b"hello").await.unwrap();
        client.shutdown().await.unwrap();
        let mut answer = String::new();
        client.read_to_string(&mut answer).await.unwrap();
        assert_eq!(answer, "hello");

        for _ in 0..2 {
            let client = UdpSocket::bind((HERE, 0)).await.unwrap();
            client.connect((HERE, free_udp)).await.unwrap();
            client.send(b"ping").await.unwrap();
            let mut buffer = [0; 100];
            let n = timeout(Duration::from_secs(5), client.recv(&mut buffer))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(&buffer[..n], b"ping");
        }
    }

    #[test]
    fn one_player_does_not_take_all_places() {
        let players = Arc::new(Players::default());
        let player = |n: u8| IpAddr::from([10, 213, 1, n]);
        let mut held: Vec<_> = (0..1000).filter_map(|_| players.enter(player(1))).collect();
        assert_eq!(held.len(), MAX_PER_PLAYER);
        held.extend((2..=255).filter_map(|n| players.enter(player(n))));
        held.extend((2..=255).filter_map(|n| players.enter(player(n))));
        held.extend((2..=255).filter_map(|n| players.enter(player(n))));
        assert_eq!(held.len(), MAX_CONNECTIONS);
        drop(held);
        assert!(lock(&players.0).is_empty());
    }
}
