//! The connections of Alan's windows, carried over one private pipe. The part with rights has the public pipe and says
//! who is an administrator; the internet part answers, and cannot say anything about who asks.

use std::{
    collections::HashMap,
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

use alan_net::util::lock;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream, duplex},
    sync::{mpsc, oneshot},
};

use crate::channel::{read_frame, write_frame};

const PIECE: usize = 16 * 1024;
const HEAD: usize = 9;
const MOST: usize = PIECE + HEAD;
/// Pieces that wait for one connection. A window that reads nothing loses its connection, and holds up nobody else.
const WAITING: usize = 256;

const OPEN: u8 = 0;
const OPEN_ADMIN: u8 = 1;
const DATA: u8 = 2;
const END: u8 = 3;

/// How long what was said last may take to arrive after the other side has ended a connection.
const LAST_WORDS: Duration = Duration::from_secs(5);

/// Where the pieces for one connection go. Dropping it cuts the connection off, also in the middle of a write.
struct Place {
    pieces: mpsc::Sender<Vec<u8>>,
    alive: oneshot::Sender<()>,
}

struct Incoming {
    pieces: mpsc::Receiver<Vec<u8>>,
    cut: oneshot::Receiver<()>,
}

fn place() -> (Place, Incoming) {
    let (to, pieces) = mpsc::channel(WAITING);
    let (alive, cut) = oneshot::channel();
    (Place { pieces: to, alive }, Incoming { pieces, cut })
}

#[derive(Clone, Default)]
struct Places(Arc<Mutex<HashMap<u64, Place>>>);

impl Places {
    fn insert(&self, id: u64, place: Place) {
        lock(&self.0).insert(id, place);
    }

    fn cut(&self, id: u64) {
        lock(&self.0).remove(&id);
    }

    /// One that has just ended may still get something.
    fn give(&self, id: u64, piece: &[u8]) {
        let mut places = lock(&self.0);
        if places
            .get(&id)
            .is_some_and(|p| p.pieces.try_send(piece.to_vec()).is_err())
        {
            places.remove(&id);
        }
    }

    /// Lets it take what is already here.
    fn end(&self, id: u64) {
        if let Some(Place { alive, .. }) = lock(&self.0).remove(&id) {
            tokio::spawn(async move {
                tokio::time::sleep(LAST_WORDS).await;
                drop(alive);
            });
        }
    }
}

fn frame(kind: u8, id: u64, data: &[u8]) -> Vec<u8> {
    [&[kind], &id.to_le_bytes()[..], data].concat()
}

fn parse(frame: &[u8]) -> io::Result<(u8, u64, &[u8])> {
    let (head, data) = frame.split_at_checked(HEAD).ok_or(io::ErrorKind::InvalidData)?;
    let id = u64::from_le_bytes(head[1..].try_into().expect("eight bytes"));
    Ok((head[0], id, data))
}

async fn write_all_of(
    mut frames: mpsc::Receiver<Vec<u8>>,
    mut to: impl AsyncWrite + Unpin,
) -> io::Result<()> {
    while let Some(frame) = frames.recv().await {
        write_frame(&mut to, &frame).await?;
    }
    Ok(())
}

/// Between one connection and the shared pipe, until either end is done.
async fn carry(
    id: u64,
    stream: impl AsyncRead + AsyncWrite,
    Incoming { mut pieces, cut }: Incoming,
    out: &mpsc::Sender<Vec<u8>>,
    mut seen: impl FnMut(&[u8]),
) {
    let (mut read, mut write) = tokio::io::split(stream);
    let there = async {
        let mut piece = vec![0; PIECE];
        while let Ok(n) = read.read(&mut piece).await {
            // Before it is passed on, so that a permission is there when it is needed.
            seen(&piece[..n]);
            if n == 0 || out.send(frame(DATA, id, &piece[..n])).await.is_err() {
                return;
            }
        }
    };
    let back = async {
        while let Some(data) = pieces.recv().await {
            if write.write_all(&data).await.is_err() {
                return;
            }
        }
    };
    tokio::select! { () = there => {}, () = back => {}, _ = cut => {} }
}

/// The side with the public pipe.
#[derive(Clone)]
pub struct Windows {
    out: mpsc::Sender<Vec<u8>>,
    places: Places,
    next: Arc<AtomicU64>,
}

impl Windows {
    /// The future carries the data, and ends when the other part does.
    pub fn new(pipe: impl AsyncRead + AsyncWrite) -> (Self, impl Future<Output = io::Result<()>>) {
        let (out, frames) = mpsc::channel(WAITING);
        let places = Places::default();
        let windows = Windows {
            out,
            places: places.clone(),
            next: Arc::default(),
        };
        let (mut read, write) = tokio::io::split(pipe);
        let reading = async move {
            while let Some(frame) = read_frame(&mut read, MOST).await? {
                let (kind, id, data) = parse(&frame)?;
                match kind {
                    DATA => places.give(id, data),
                    END => places.end(id),
                    _ => return Err(io::ErrorKind::InvalidData.into()),
                }
            }
            Ok(())
        };
        let work = async {
            tokio::select! { r = reading => r, r = write_all_of(frames, write) => r }
        };
        (windows, work)
    }

    /// Serves one window. `seen` gets everything that it sends, before the other part does.
    pub async fn serve(&self, stream: impl AsyncRead + AsyncWrite, admin: bool, seen: impl FnMut(&[u8])) {
        let id = self.next.fetch_add(1, Relaxed);
        let (place, incoming) = place();
        self.places.insert(id, place);
        let open = if admin { OPEN_ADMIN } else { OPEN };
        if self.out.send(frame(open, id, &[])).await.is_ok() {
            carry(id, stream, incoming, &self.out, seen).await;
            let _ = self.out.send(frame(END, id, &[])).await;
        }
        self.places.cut(id);
    }
}

/// The internet part's side: `serve` gets each window's connection, and whether it has admin rights. Ends when the
/// other part does.
pub async fn accept<F>(
    pipe: impl AsyncRead + AsyncWrite + Send + 'static,
    serve: impl Fn(DuplexStream, bool) -> F,
) -> io::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    let (out, frames) = mpsc::channel(WAITING);
    let places = Places::default();
    let (mut read, write) = tokio::io::split(pipe);
    let reading = async {
        while let Some(received) = read_frame(&mut read, MOST).await? {
            let (kind, id, data) = parse(&received)?;
            match kind {
                OPEN | OPEN_ADMIN => {
                    let (place, incoming) = place();
                    places.insert(id, place);
                    let (ours, theirs) = duplex(PIECE);
                    tokio::spawn(serve(theirs, kind == OPEN_ADMIN));
                    let (out, places) = (out.clone(), places.clone());
                    tokio::spawn(async move {
                        carry(id, ours, incoming, &out, |_| {}).await;
                        places.cut(id);
                        let _ = out.send(frame(END, id, &[])).await;
                    });
                }
                DATA => places.give(id, data),
                END => places.end(id),
                _ => return Err(io::ErrorKind::InvalidData.into()),
            }
        }
        Ok(())
    };
    tokio::select! { r = reading => r, r = write_all_of(frames, write) => r }
}

#[cfg(test)]
mod tests {
    use tokio::time::timeout;

    use super::*;

    /// Says first whether it was told that it has admin rights, then repeats what it hears.
    async fn echo(mut stream: DuplexStream, admin: bool) {
        let _ = stream.write_all(&[u8::from(admin)]).await;
        let (mut read, mut write) = tokio::io::split(stream);
        let _ = tokio::io::copy(&mut read, &mut write).await;
    }

    fn start() -> Windows {
        let (one, other) = duplex(1024);
        let (windows, work) = Windows::new(one);
        tokio::spawn(work);
        tokio::spawn(accept(other, echo));
        windows
    }

    fn connect(windows: &Windows, admin: bool) -> DuplexStream {
        let (ours, theirs) = duplex(1024);
        let windows = windows.clone();
        tokio::spawn(async move { windows.serve(theirs, admin, |_| {}).await });
        ours
    }

    #[tokio::test]
    async fn each_window_gets_its_own_answers() {
        let windows = start();
        let mut all: Vec<_> = (0..16).map(|n| connect(&windows, n % 2 == 1)).collect();
        for (n, window) in all.iter_mut().enumerate() {
            assert_eq!(window.read_u8().await.unwrap(), (n % 2) as u8);
            window.write_all(&[n as u8; 1000]).await.unwrap();
        }
        for (n, window) in all.iter_mut().enumerate() {
            let mut answer = [0; 1000];
            window.read_exact(&mut answer).await.unwrap();
            assert_eq!(answer, [n as u8; 1000]);
        }
        drop(all);
        let empty = async {
            while !lock(&windows.places.0).is_empty() {
                tokio::task::yield_now().await
            }
        };
        timeout(Duration::from_secs(5), empty).await.unwrap();
    }

    #[tokio::test]
    async fn a_window_that_reads_nothing_holds_up_nobody() {
        let windows = start();
        let mut lazy = connect(&windows, false);
        let flood = async {
            // Ends when the connection is taken away.
            while lazy.write_all(&[1; 1024]).await.is_ok() {}
        };
        timeout(Duration::from_secs(20), flood).await.unwrap();
        let mut other = connect(&windows, false);
        let mut answer = [0; 3];
        other.write_all(b"ab").await.unwrap();
        timeout(Duration::from_secs(5), other.read_exact(&mut answer))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&answer, b"\0ab");
    }
}
