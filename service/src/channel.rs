//! Private connections between the part with rights and the internet part. Each is a pipe with exactly two ends, both
//! opened here; the internet part inherits its end, so it never has to find or open anything.

use std::{io, os::windows::io::AsRawHandle};

use anyhow::{Context, Result, ensure};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::windows::named_pipe::{NamedPipeClient, NamedPipeServer, ServerOptions},
};
use windows::{
    Win32::{
        Foundation::{GENERIC_READ, GENERIC_WRITE, HANDLE},
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING, SECURITY_ANONYMOUS,
            SECURITY_SQOS_PRESENT,
        },
        System::{Pipes::GetNamedPipeClientProcessId, Threading::GetCurrentProcessId},
    },
    core::HSTRING,
};

use crate::{folder::random, win::Handle};

/// Our end, and the one to be inherited. Drop the second once the other process has it: only then does the connection
/// end together with that process.
pub async fn pair() -> Result<(NamedPipeServer, Handle)> {
    let path = format!(r"\\.\pipe\alan-inside-{}", random()?);
    let server = ServerOptions::new()
        .first_pipe_instance(true)
        .max_instances(1)
        .reject_remote_clients(true)
        .create(&path)
        .context("cannot create a private pipe")?;
    // SAFETY: the name outlives the call; `Handle` closes the end.
    let other = unsafe {
        CreateFileW(
            &HSTRING::from(&path),
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            // We are not to be impersonated by whoever has the other end.
            FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
            None,
        )
    };
    let other = Handle(other.context("cannot open a private pipe")?);
    server.connect().await?;
    let mut client = 0;
    // SAFETY: the pipe is open, and there is room for the answer.
    unsafe {
        GetNamedPipeClientProcessId(HANDLE(server.as_raw_handle()), &mut client)?;
        ensure!(
            client == GetCurrentProcessId(),
            "another program took the private pipe"
        );
    }
    Ok((server, other))
}

/// The end that this process has inherited.
///
/// # Safety
/// `handle` is such an end, and nothing else uses it.
pub unsafe fn inherited(handle: usize) -> io::Result<NamedPipeClient> {
    unsafe { NamedPipeClient::from_raw_handle(handle as *mut _) }
}

/// A length (4 bytes, the lowest first) and so many bytes.
pub async fn write_frame(to: &mut (impl AsyncWrite + Unpin), frame: &[u8]) -> io::Result<()> {
    let length = u32::try_from(frame.len()).map_err(|_| io::ErrorKind::InvalidInput)?;
    let mut all = Vec::with_capacity(4 + frame.len());
    all.extend_from_slice(&length.to_le_bytes());
    all.extend_from_slice(frame);
    to.write_all(&all).await
}

/// `None` when the other side has ended the connection. A longer frame than `most` is an error: the other side may be
/// taken over, so it does not decide how much memory we use.
pub async fn read_frame(from: &mut (impl AsyncRead + Unpin), most: usize) -> io::Result<Option<Vec<u8>>> {
    let mut length = [0; 4];
    match from.read_exact(&mut length).await {
        Err(e) if matches!(e.kind(), io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe) => {
            return Ok(None);
        }
        read => read?,
    };
    let length = u32::from_le_bytes(length) as usize;
    if length > most {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "a frame is too long"));
    }
    let mut frame = vec![0; length];
    from.read_exact(&mut frame).await?;
    Ok(Some(frame))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_arrive_whole_and_the_end_is_seen() {
        let (mut ours, other) = pair().await.unwrap();
        let mut theirs = unsafe { inherited(other.0.0 as usize) }.unwrap();
        std::mem::forget(other);
        write_frame(&mut ours, b"one").await.unwrap();
        write_frame(&mut ours, b"").await.unwrap();
        assert_eq!(read_frame(&mut theirs, 3).await.unwrap().unwrap(), b"one");
        assert_eq!(read_frame(&mut theirs, 3).await.unwrap().unwrap(), b"");
        write_frame(&mut theirs, b"back").await.unwrap();
        assert_eq!(read_frame(&mut ours, 4).await.unwrap().unwrap(), b"back");
        drop(theirs);
        assert!(read_frame(&mut ours, 4).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_frame_that_is_too_long_is_refused_unread() {
        let (mut ours, other) = pair().await.unwrap();
        let mut theirs = unsafe { inherited(other.0.0 as usize) }.unwrap();
        std::mem::forget(other);
        theirs.write_all(&u32::MAX.to_le_bytes()).await.unwrap();
        let error = read_frame(&mut ours, 1024).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
}
