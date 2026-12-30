//! Two whole services, each split in two processes, with the real control service on this PC:
//!
//!     node harness/worker.mjs        (prints when it is ready)
//!     ALAN_TEST_CONTROL=http://127.0.0.1:8791 cargo test -p alan-service --test split -- --ignored
//!
//! Without admin rights there is no adapter, so they get as far as switching on.
#![cfg(all(windows, debug_assertions))]

use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use alan_core::Secret;
use data_encoding::HEXLOWER;
use serde_json::{Value, json};

struct Service {
    child: Child,
    pipe: BufReader<File>,
    state: tempfile::TempDir,
    next: u64,
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start(name: &str, keys: &[(&str, &Secret)], alan: &Secret) -> Service {
    let state = tempfile::tempdir().unwrap();
    for (file, key) in keys {
        fs::write(state.path().join(file), HEXLOWER.encode(&key.to_bytes())).unwrap();
    }
    let path = format!(r"\\.\pipe\alan-test-split-{name}-{}", std::process::id());
    let control = std::env::var("ALAN_TEST_CONTROL").expect("ALAN_TEST_CONTROL is not set");
    let child = Command::new(env!("CARGO_BIN_EXE_alan-service"))
        .arg("console")
        .arg(state.path())
        .args([&path, &control, &alan.id().to_string()])
        .env("ALAN_ALL_ARE_ADMINS", "1")
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    let pipe = loop {
        match File::options().read(true).write(true).open(&path) {
            Ok(pipe) => break BufReader::new(pipe),
            Err(e) => assert!(Instant::now() < end, "{e}"),
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut service = Service {
        child,
        pipe,
        state,
        next: 1,
    };
    assert_eq!(service.ask(json!({"do": "hello", "protocol": 1}))["ok"], true);
    service
}

impl Service {
    fn ask(&mut self, mut request: Value) -> Value {
        self.next += 1;
        request["id"] = self.next.into();
        self.pipe
            .get_mut()
            .write_all(format!("{request}\n").as_bytes())
            .unwrap();
        loop {
            let line = self.line();
            if line["id"] == self.next {
                return line;
            }
        }
    }

    fn line(&mut self) -> Value {
        let mut line = String::new();
        self.pipe.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    fn done(&mut self, request: Value) -> Value {
        let answer = self.ask(request);
        assert_eq!(answer["ok"], true, "{answer}");
        answer
    }
}

#[test]
#[ignore = "needs harness/worker.mjs"]
fn a_room_is_made_shared_and_ruled_without_its_keys() {
    // Those that harness/worker.mjs knows.
    let (alan, device) = (Secret::from_bytes(&[2; 32]), Secret::from_bytes(&[11; 32]));
    let mut one = start("one", &[("alan.key", &alan), ("device.key", &device)], &alan);
    let mut two = start("two", &[], &alan);

    // Signed with the Alan key, then with the new room's.
    one.done(json!({"do": "admin_creators", "device": device.id(), "allowed": true}));
    let room = one.done(json!({"do": "create_room", "name": "home"}))["room"].clone();
    one.done(json!({"do": "rules", "room": room, "invite": "members"}));
    let link = one.done(json!({"do": "invite", "room": room, "label": "", "hours": 24}))["link"].clone();
    assert_eq!(two.done(json!({"do": "join", "code": link}))["room"], room);

    for file in [
        "alan.key",
        "device.key",
        &format!("room-{}.key", room.as_str().unwrap()),
    ] {
        let key = fs::read(one.state.path().join(file)).unwrap();
        assert!(key.starts_with(b"dpapi 1\n"), "{file}");
    }

    // Through both processes to Windows and back: creating an adapter needs admin rights.
    if std::env::var_os("ALAN_TEST_ELEVATED").is_none() {
        two.done(json!({"do": "on"}));
        let end = Instant::now() + Duration::from_secs(20);
        while two.line()["problem"]["code"] != "adapter_failed" {
            assert!(Instant::now() < end, "no word about the adapter");
        }
    }
    let gone = one.done(json!({"do": "delete_room", "room": room}));
    assert_eq!(gone["ok"], true);
}
