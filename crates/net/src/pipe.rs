//! The service pipe: one JSON object per line, over any stream.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

use anyhow::Result;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    sync::{Semaphore, mpsc},
    task::JoinSet,
    time::Instant,
};
use tracing::{info, warn};
#[cfg(windows)]
use {
    tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions},
    tokio::sync::watch,
};

use crate::{
    commands::{Client, Request},
    daemon::{Daemon, Failure},
};

const MAX_REQUEST: u64 = 64 * 1024;
const MAX_CONNECTIONS: usize = 16;
/// Of one connection at once. Whoever sends more waits.
const MAX_RUNNING: usize = 8;
const BETWEEN_STATES: Duration = Duration::from_millis(500);

/// `admin`: the other end has admin rights on this system.
pub async fn serve_connection(
    daemon: Daemon,
    stream: impl AsyncRead + AsyncWrite + Send + 'static,
    admin: bool,
) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let connection = NEXT.fetch_add(1, Relaxed);
    let (read, mut write) = tokio::io::split(stream);
    let (answers, mut lines) = mpsc::channel::<String>(16);

    let mut tasks = JoinSet::new();
    tasks.spawn(async move {
        while let Some(mut line) = lines.recv().await {
            line.push('\n');
            if write.write_all(line.as_bytes()).await.is_err() {
                return;
            }
        }
    });
    let of_reader = daemon.clone();
    tasks.spawn(async move {
        let client = Client {
            connection: Some(connection),
            admin,
        };
        read_requests(of_reader, read, answers, client).await
    });
    // The first to end ends the connection.
    tasks.join_next().await;
    tasks.abort_all();
    daemon.gone(connection);
}

async fn read_requests(
    daemon: Daemon,
    read: impl AsyncRead + Send + Unpin,
    answers: mpsc::Sender<String>,
    client: Client,
) {
    let mut read = BufReader::new(read);
    let running = Arc::new(Semaphore::new(MAX_RUNNING));
    let mut tasks = JoinSet::new();
    let mut greeted = false;
    while let Some(line) = next_line(&mut read).await {
        while tasks.try_join_next().is_some() {}
        let Ok(Value::Object(mut request)) = serde_json::from_slice(&line) else {
            return;
        };
        let Some(id) = request.remove("id").and_then(|id| id.as_u64()) else {
            return;
        };
        let request = Request::parse(request.into());
        let hello = matches!(request, Ok(Request::Hello { .. })) && !std::mem::replace(&mut greeted, true);
        let Ok(place) = running.clone().acquire_owned().await else {
            return;
        };
        let (daemon, answers) = (daemon.clone(), answers.clone());
        // A slow one, such as joining, must not hold up switching off.
        tasks.spawn(async move {
            let result = match request {
                // On its own, so that a closed window does not leave a new room half made.
                Ok(request) => {
                    let work = daemon.clone();
                    let work = tokio::spawn(async move { work.handle(request, client).await });
                    work.await
                        .unwrap_or_else(|_| Err(Failure::new("internal", "the service failed")))
                }
                Err(e) => Err(e),
            };
            drop(place);
            let ok = result.is_ok();
            let mut answer = result.unwrap_or_else(|e| json!({"error": e.code, "message": e.message}));
            answer["id"] = id.into();
            answer["ok"] = ok.into();
            if answers.send(answer.to_string()).await.is_ok() && hello && ok {
                send_states(daemon, answers).await;
            }
        });
    }
}

async fn send_states(daemon: Daemon, answers: mpsc::Sender<String>) {
    let mut states = daemon.states();
    while states.changed().await.is_ok() {
        let start = Instant::now();
        let state = states.borrow_and_update().to_string();
        if answers.send(state).await.is_err() {
            return;
        }
        tokio::time::sleep_until(start + BETWEEN_STATES).await;
    }
}

/// `None` at the end of the connection, and for a line that is too long.
async fn next_line(read: &mut (impl AsyncBufRead + Unpin)) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    read.take(MAX_REQUEST).read_until(b'\n', &mut line).await.ok()?;
    (line.pop() == Some(b'\n')).then_some(line)
}

/// Accepts connections for as long as it is polled. Only root has admin rights, except for tests.
#[cfg(unix)]
pub async fn listen(daemon: &Daemon, path: &str, all_are_admins: bool) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    use anyhow::Context;
    use tokio::net::{UnixListener, UnixStream};

    if UnixStream::connect(path).await.is_ok() {
        anyhow::bail!("{path} is used by another Alan");
    }
    let _ = std::fs::remove_file(path);
    // Under a name that nobody looks for until only we may use it.
    let new = format!("{path}.{}", std::process::id());
    let listener = UnixListener::bind(&new).with_context(|| format!("cannot create {new}"))?;
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o600))?;
    std::fs::rename(&new, path)?;
    info!("listening at {path}");
    let places = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let place = places.clone().acquire_owned().await?;
        match listener.accept().await {
            Ok((stream, _)) => {
                let daemon = daemon.clone();
                let admin = all_are_admins || stream.peer_cred().is_ok_and(|peer| peer.uid() == 0);
                tokio::spawn(async move {
                    serve_connection(daemon, stream, admin).await;
                    drop(place);
                });
            }
            Err(e) => {
                warn!("{path}: {e}");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

/// A pipe for this user, for tests. Nobody has admin rights there unless all have them. The Windows service gives
/// `listen_with` the access for the right users.
#[cfg(windows)]
pub async fn listen(daemon: &Daemon, path: &str, all_are_admins: bool) -> Result<()> {
    listen_with(
        path,
        |options| options.create(path),
        |_| all_are_admins,
        &watch::Sender::new(0),
        |stream, admin| serve_connection(daemon.clone(), stream, admin),
    )
    .await
}

/// `create` makes one more end of the pipe with the options that it gets. `is_admin` says of a new connection whether the
/// other end has admin rights. `clients` follows how many are connected. `serve` gets each connection, and whether it is
/// an administrator's.
#[cfg(windows)]
pub async fn listen_with<F: Future<Output = ()> + Send + 'static>(
    path: &str,
    create: impl Fn(&ServerOptions) -> std::io::Result<NamedPipeServer>,
    is_admin: impl Fn(&NamedPipeServer) -> bool,
    clients: &watch::Sender<usize>,
    serve: impl Fn(NamedPipeServer, bool) -> F,
) -> Result<()> {
    let mut options = ServerOptions::new();
    options.reject_remote_clients(true);
    let mut next = create(options.clone().first_pipe_instance(true))?;
    info!("listening at {path}");
    let places = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    loop {
        let place = places.clone().acquire_owned().await?;
        let connected = next.connect().await;
        let stream = std::mem::replace(&mut next, create(&options)?);
        if let Err(e) = connected {
            // It came and went.
            warn!("{path}: {e}");
            continue;
        }
        clients.send_modify(|n| *n += 1);
        let clients = clients.clone();
        let admin = is_admin(&stream);
        let work = serve(stream, admin);
        tokio::spawn(async move {
            work.await;
            clients.send_modify(|n| *n -= 1);
            drop(place);
        });
    }
}

#[cfg(unix)]
pub async fn connect(path: &str) -> std::io::Result<tokio::net::UnixStream> {
    tokio::net::UnixStream::connect(path).await
}

#[cfg(windows)]
pub async fn connect(path: &str) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    tokio::net::windows::named_pipe::ClientOptions::new().open(path)
}

pub const DEFAULT_PATH: &str = if cfg!(windows) {
    r"\\.\pipe\alan"
} else {
    "/run/alan.sock"
};
