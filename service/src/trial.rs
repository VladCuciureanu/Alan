//! For tests/sandbox.rs, only in debug builds: tries one thing, inside the sandbox or outside, and tells what came of it.
//!
//!     alan-service.exe trial <free|user|system> <what> <argument>...

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    mem::ManuallyDrop,
    net::{TcpListener, TcpStream, UdpSocket},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::Arc,
    time::Duration,
};

use alan_core::desk::Desk;
use alan_net::{
    control::{DeskError, Line, Shown},
    util::new_secret,
};
use anyhow::{Context, Result, bail};
use iroh::{Endpoint, endpoint::presets};
use windows::{
    Win32::{
        Foundation::{HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WIN32_ERROR},
        NetworkManagement::IpHelper::{
            GAA_FLAG_INCLUDE_GATEWAYS, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
        },
        Networking::WinSock::AF_UNSPEC,
        System::{
            Registry::{
                HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_SET_VALUE, RegCloseKey, RegOpenKeyExW,
            },
            Threading::{OpenProcess, PROCESS_ACCESS_RIGHTS},
        },
    },
    core::HSTRING,
};

use crate::{
    sandbox::{Account, spawn},
    win::Handle,
};

/// Prints `<process> <parent>` first, then what the trial says, and ends with its exit code.
pub fn run(place: &str, what: &[&str]) -> Result<u32> {
    let account = match place {
        "free" => {
            println!("{} 0", std::process::id());
            println!("{}", said(try_it(what)));
            return Ok(0);
        }
        "user" => Account::ThisUser,
        "system" => Account::LocalService,
        _ => bail!("free, user or system"),
    };
    let (read, write) = std::io::pipe()?;
    let write = OwnedHandle::from(write);
    // This one could be inherited, but is on the list only if the trial says so.
    let file = fs::File::open(std::env::current_exe()?)?;
    let other = HANDLE(file.as_raw_handle());
    // SAFETY: open.
    unsafe { SetHandleInformation(other, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)? };

    let numbers = [write.as_raw_handle(), file.as_raw_handle()].map(|h| (h as usize).to_string());
    let us = std::process::id().to_string();
    let fill = |arg: &&str| match *arg {
        "PARENT" => us.clone(),
        "LISTED" | "UNLISTED" => numbers[1].clone(),
        arg => arg.into(),
    };
    let listed_too = what.contains(&"LISTED");
    let what: Vec<String> = what.iter().map(fill).collect();
    let mut args = vec!["trial-inside", &numbers[0]];
    args.extend(what.iter().map(String::as_str));
    let mut listed = vec![HANDLE(write.as_raw_handle())];
    listed.extend(listed_too.then_some(other));
    let child = spawn(account, &args, &listed)?;
    println!("{} {us}", child.id());
    drop(write);
    for line in BufReader::new(read).lines() {
        println!("{}", line?);
    }
    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    let code = runtime.block_on(child.wait());
    if code != 0 {
        println!("ended: {code:#x}");
    }
    Ok(code)
}

pub fn inside(answers: &str, what: &[&str]) -> Result<()> {
    // SAFETY: the other side passed this handle on, and nobody else here knows it.
    let mut answers = unsafe { fs::File::from_raw_handle(answers.parse::<usize>()? as _) };
    let log = answers.try_clone()?;
    tracing_subscriber::fmt()
        .with_env_filter("warn")
        .with_ansi(false)
        .with_writer(std::sync::Mutex::new(log))
        .init();
    writeln!(answers, "{}", said(try_it(what)))?;
    Ok(())
}

fn said(result: Result<String>) -> String {
    match result {
        Ok(text) => format!("done: {text}"),
        Err(e) => format!("failed: {e:?}").replace('\n', " "),
    }
}

fn try_it(what: &[&str]) -> Result<String> {
    let nothing = |()| String::new();
    match *what {
        ["read", path] => Ok(fs::read(path)?.len().to_string()),
        ["write", path] => Ok(fs::write(path, "x").map(nothing)?),
        ["open-process", id, rights] => {
            let rights = PROCESS_ACCESS_RIGHTS(rights.parse()?);
            // SAFETY: closed by `Handle`.
            let opened = unsafe { OpenProcess(rights, false, id.parse()?) }?;
            drop(Handle(opened));
            Ok(String::new())
        }
        ["registry", root, path] => {
            let root = match root {
                "user" => HKEY_CURRENT_USER,
                _ => HKEY_LOCAL_MACHINE,
            };
            let mut key = HKEY::default();
            // SAFETY: closed when it was opened.
            unsafe {
                RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_SET_VALUE, &mut key).ok()?;
                let _ = RegCloseKey(key);
            }
            Ok(String::new())
        }
        ["start", program] => {
            let status = std::process::Command::new(program)
                .args(["/c", "exit 7"])
                .status()?;
            Ok(status.code().unwrap_or_default().to_string())
        }
        ["handle", number] => {
            // SAFETY: not ours to close. It may be anything, which is what is tried.
            let file = unsafe { fs::File::from_raw_handle(number.parse::<usize>()? as _) };
            let mut start = [0; 2];
            ManuallyDrop::new(file).read_exact(&mut start)?;
            Ok(String::from_utf8_lossy(&start).into())
        }
        ["udp"] => {
            let (one, two) = (UdpSocket::bind("127.0.0.1:0")?, UdpSocket::bind("127.0.0.1:0")?);
            two.set_read_timeout(Some(Duration::from_secs(5)))?;
            one.send_to(b"hello", two.local_addr()?)?;
            let mut buffer = [0; 9];
            Ok(two.recv(&mut buffer)?.to_string())
        }
        ["tcp"] => {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let mut one = TcpStream::connect(listener.local_addr()?)?;
            one.write_all(b"hello")?;
            drop(one);
            let mut text = String::new();
            listener.accept()?.0.read_to_string(&mut text)?;
            Ok(text)
        }
        ["interfaces"] => {
            // As netdev asks, which iroh and alan-net use.
            let mut buffer = vec![0u64; 16 * 1024];
            let mut size = size_of_val(&buffer[..]) as u32;
            let mut next = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
            let mut count = 0;
            // SAFETY: the buffer has the size that is given, and the list lies in it.
            unsafe {
                let result = GetAdaptersAddresses(
                    AF_UNSPEC.0.into(),
                    GAA_FLAG_INCLUDE_GATEWAYS,
                    None,
                    Some(next),
                    &mut size,
                );
                WIN32_ERROR(result).ok()?;
                while let Some(one) = next.as_ref() {
                    count += usize::from(!one.FirstUnicastAddress.is_null());
                    next = one.Next;
                }
            }
            Ok(count.to_string())
        }
        ["https", url] => runtime()?.block_on(async {
            let desk = Desk {
                id: new_secret().id(),
                address: url.into(),
            };
            let line = Line::new(desk, new_secret(), Arc::new(|_, _| {}))?;
            // It may well refuse a device that it does not know, or be no front desk: an answer is an answer.
            match line.connect(Shown::Nothing).await {
                Err(DeskError::Down(why)) if why.starts_with("status ") => Ok("an answer".into()),
                Ok(_) | Err(DeskError::Refused { .. } | DeskError::Newer | DeskError::Changed) => {
                    Ok("an answer".into())
                }
                Err(e) => Err(e.into()),
            }
        }),
        ["iroh"] => runtime()?.block_on(async {
            // On 127.0.0.1 only, so the way to the relay is the only one out.
            let builder = Endpoint::builder(presets::N0).clear_ip_transports();
            let endpoint = builder.bind_addr("127.0.0.1:0")?.bind().await?;
            let online = tokio::time::timeout(Duration::from_secs(20), endpoint.online()).await;
            online.context("no relay")?;
            Ok("online".into())
        }),
        ["sleep"] => {
            std::thread::sleep(Duration::from_secs(60));
            Ok(String::new())
        }
        _ => bail!("nothing known"),
    }
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread().enable_all().build()?)
}
