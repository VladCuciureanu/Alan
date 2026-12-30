//! What the internet part asks the part with rights: one request, one answer, in order.

use std::{io, sync::mpsc, thread};

use anyhow::{Context, Result};
use serde::{Serialize, de::DeserializeOwned};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::channel::{read_frame, write_frame};

/// Rooms as they are stored are the largest thing that is passed.
const MOST: usize = 16 * 1024 * 1024;

type Call = (Vec<u8>, mpsc::Sender<Vec<u8>>);

/// The asking side. Its callers are not async and may wait for the firewall for seconds, so the pipe has a thread and a
/// runtime of its own: it must not depend on a thread that waits for it.
pub struct Caller(mpsc::Sender<Call>);

impl Caller {
    /// `open` runs on the new thread, where the pipe then belongs.
    pub fn start<S>(open: impl FnOnce() -> io::Result<S> + Send + 'static) -> Result<Self>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let (calls, waiting) = mpsc::channel::<Call>();
        let (ready, opened) = mpsc::channel();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        thread::spawn(move || {
            let guard = runtime.enter();
            let mut pipe = match open() {
                Ok(pipe) => pipe,
                Err(e) => return drop(ready.send(Err(e))),
            };
            drop(guard);
            let _ = ready.send(Ok(()));
            for (request, answer) in waiting {
                let result = runtime.block_on(async {
                    write_frame(&mut pipe, &request).await?;
                    read_frame(&mut pipe, MOST).await
                });
                // Without an answer the caller sees that the channel has ended.
                let Ok(Some(result)) = result else { return };
                let _ = answer.send(result);
            }
        });
        opened.recv().context("the thread for calls ended")??;
        Ok(Caller(calls))
    }

    /// The outer error: the part with rights is gone. The inner one is its answer.
    pub fn call<T: DeserializeOwned, E: DeserializeOwned>(
        &self,
        request: &impl Serialize,
    ) -> Result<std::result::Result<T, E>> {
        let (answer, answered) = mpsc::channel();
        let gone = "the other part of Alan's service is gone";
        self.0
            .send((serde_json::to_vec(request)?, answer))
            .ok()
            .context(gone)?;
        Ok(serde_json::from_slice(&answered.recv().context(gone)?)?)
    }
}

/// The answering side. Ends when the other side does, and at the first thing that is no request.
pub async fn answer<R, A>(
    mut pipe: impl AsyncRead + AsyncWrite + Unpin,
    work: impl Fn(R) -> A + Clone + Send + 'static,
) -> Result<()>
where
    R: DeserializeOwned + Send + 'static,
    A: Serialize + Send + 'static,
{
    while let Some(request) = read_frame(&mut pipe, MOST).await? {
        let request = serde_json::from_slice(&request).context("not a request")?;
        let work = work.clone();
        let answer = tokio::task::spawn_blocking(move || serde_json::to_vec(&work(request))).await??;
        write_frame(&mut pipe, &answer).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use tokio::io::duplex;

    use super::*;

    fn double(n: u32) -> std::result::Result<u32, String> {
        n.checked_mul(2).ok_or("too large".into())
    }

    /// With one worker only: a waiting caller must not stop the pipe.
    #[tokio::test]
    async fn calls_are_answered_in_order_and_end_with_the_other_side() {
        let (asking, answering) = duplex(64);
        let other = tokio::spawn(answer(answering, double));
        let caller = Caller::start(move || Ok(asking)).unwrap();
        let caller = tokio::task::spawn_blocking(move || {
            for n in 0..100 {
                assert_eq!(caller.call::<u32, String>(&n).unwrap(), Ok(n * 2));
            }
            assert_eq!(
                caller.call::<u32, String>(&u32::MAX).unwrap(),
                Err("too large".into())
            );
            caller
        })
        .await
        .unwrap();
        other.abort();
        let _ = other.await;
        assert!(caller.call::<u32, String>(&1).is_err());
    }

    #[tokio::test]
    async fn nonsense_ends_the_connection() {
        let (mut asking, answering) = duplex(64);
        write_frame(&mut asking, b"{\"not\": 1}").await.unwrap();
        assert!(answer(answering, double).await.is_err());
    }
}
