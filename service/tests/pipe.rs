//! The service's pipe, run as an ordinary program of the current user.
#![cfg(windows)]

use std::{
    fs::File,
    io::{BufRead, BufReader, Write},
    os::windows::fs::OpenOptionsExt,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

struct Service {
    child: Child,
    pipe: String,
    _state: tempfile::TempDir,
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start(name: &str) -> Service {
    let state = tempfile::tempdir().unwrap();
    let pipe = format!(r"\\.\pipe\alan-test-{name}-{}", std::process::id());
    Service {
        child: spawn(state.path(), &pipe),
        pipe,
        _state: state,
    }
}

fn spawn(state: &std::path::Path, pipe: &str) -> Child {
    command(state, pipe).spawn().unwrap()
}

fn command(state: &std::path::Path, pipe: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_alan-service"));
    // Without any front desk, like a new Alan.
    command.arg("console").arg(state).arg(pipe);
    command.stderr(Stdio::null());
    command
}

/// Read and write, or with exactly these rights, as the window does.
fn open(pipe: &str, rights: Option<u32>) -> std::io::Result<File> {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let mut options = File::options();
        options.read(true).write(true);
        if let Some(rights) = rights {
            options.access_mode(rights);
        }
        match options.open(pipe) {
            // Not there yet, or all ends are busy.
            Err(e) if matches!(e.raw_os_error(), Some(2 | 231)) && Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

fn hello(mut pipe: File) -> Value {
    pipe.write_all(b"{\"id\":1,\"do\":\"hello\",\"protocol\":2}\n")
        .unwrap();
    let mut line = String::new();
    BufReader::new(pipe).read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

#[test]
fn it_answers_its_user_and_ends_when_nobody_is_left() {
    let mut service = start("use");
    let first = open(&service.pipe, None).unwrap();
    let answer = hello(first.try_clone().unwrap());
    assert_eq!(
        (&answer["ok"], &answer["state"]["power"]),
        (&json!(true), &json!("off"))
    );

    // Longer than the time after which an unused one ends.
    std::thread::sleep(Duration::from_secs(12));
    assert!(
        service.child.try_wait().unwrap().is_none(),
        "it ended although somebody is connected"
    );
    drop(first);
    let left = Instant::now();
    let status = loop {
        if let Some(status) = service.child.try_wait().unwrap() {
            break status;
        }
        assert!(left.elapsed() < Duration::from_secs(20), "it does not end");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(status.success());
    assert!(left.elapsed() > Duration::from_secs(8), "{:?}", left.elapsed());
}

/// Shows something only without admin rights, see `tests_are_elevated`. `ALAN_ALL_ARE_ADMINS` is only in this build.
#[test]
fn an_ordinary_program_cannot_use_an_owner_key() {
    const SECURITY_IDENTIFICATION: u32 = 0x1_0000;
    let ban = json!({"id": 1, "do": "admin_ban", "desk": "11".repeat(32), "device": "22".repeat(32), "banned": true});
    let ask = |service: &Service, flags: Option<u32>| {
        drop(open(&service.pipe, None).unwrap());
        let mut options = File::options();
        options.read(true).write(true);
        flags.inspect(|flags| _ = options.security_qos_flags(*flags));
        let end = Instant::now() + Duration::from_secs(5);
        let mut pipe = loop {
            match options.open(&service.pipe) {
                Err(e) if e.raw_os_error() == Some(231) && Instant::now() < end => {}
                pipe => break pipe.unwrap(),
            }
        };
        pipe.write_all(format!("{ban}\n").as_bytes()).unwrap();
        let mut line = String::new();
        BufReader::new(pipe).read_line(&mut line).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()["error"].clone()
    };
    let service = start("admin");
    if std::env::var_os("ALAN_TEST_ELEVATED").is_none() {
        assert_eq!(ask(&service, None), "needs_admin");
        assert_eq!(ask(&service, Some(SECURITY_IDENTIFICATION)), "needs_admin");
    }

    let state = tempfile::tempdir().unwrap();
    let pipe = format!("{}-all", service.pipe);
    let mut command = command(state.path(), &pipe);
    let child = command.env("ALAN_ALL_ARE_ADMINS", "1").spawn().unwrap();
    let service = Service {
        child,
        pipe,
        _state: state,
    };
    // It gets as far as the front desk, which is not here.
    assert_ne!(ask(&service, None), "needs_admin");
}

#[test]
fn a_second_one_cannot_share_the_pipe() {
    let service = start("twice");
    let _held = open(&service.pipe, None).unwrap();
    let other = tempfile::tempdir().unwrap();
    let mut second = spawn(other.path(), &service.pipe);
    assert!(!second.wait().unwrap().success());
}

#[test]
fn keys_on_disk_are_encrypted() {
    let service = start("keys");
    hello(open(&service.pipe, None).unwrap());
    let key = std::fs::read(service._state.path().join("device.key")).unwrap();
    assert!(key.starts_with(b"dpapi 1\n"));
}

#[test]
fn a_client_needs_no_right_to_add_ends() {
    let service = start("rights");
    // Everything of GENERIC_READ | GENERIC_WRITE but FILE_CREATE_PIPE_INSTANCE.
    assert_eq!(hello(open(&service.pipe, Some(0x12_019b)).unwrap())["ok"], true);
}
