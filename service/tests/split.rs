//! Two whole services, each split in two processes, with the real front desk on this PC:
//!
//!     node tests/front-desk.mjs        (prints when it is ready; anew for each run, as only one can set it up)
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

use alan_core::code::Code;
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

fn start(name: &str) -> Service {
    let state = tempfile::tempdir().unwrap();
    let path = format!(r"\\.\pipe\alan-test-split-{name}-{}", std::process::id());
    let control = std::env::var("ALAN_TEST_CONTROL").expect("ALAN_TEST_CONTROL is not set");
    let child = Command::new(env!("CARGO_BIN_EXE_alan-service"))
        .arg("console")
        .arg(state.path())
        .args([&path, &control])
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
    assert_eq!(service.ask(json!({"do": "hello", "protocol": 2}))["ok"], true);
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
#[ignore = "needs tests/front-desk.mjs"]
fn a_room_is_made_shared_and_ruled_without_its_keys() {
    let mut one = start("one");
    let mut two = start("two");

    // Set up with a key that stays in the part with rights.
    let control = std::env::var("ALAN_TEST_CONTROL").unwrap();
    let port = control.rsplit(':').next().unwrap();
    let link = fs::read_to_string(format!("../tests/run/front-desk-{port}/setup-link")).unwrap();
    let added = one.done(json!({"do": "add_desk", "code": link}));
    let backup = Code::parse(added["backup"].as_str().unwrap()).unwrap();
    assert!(matches!(backup, Code::OwnerBackup { .. }));
    let desk = added["desk"].clone();
    // Signed with it, then with the new room's.
    let device = "22".repeat(32);
    one.done(json!({"do": "admin_ban", "desk": desk, "device": device, "banned": true}));
    one.done(json!({"do": "desk_rules", "desk": desk, "invites_let_in": false}));
    let pass = one.done(json!({
        "do": "make_pass", "desk": desk, "name": "Friends", "uses": 1, "days": 1, "create": false, "note": "Two",
    }));
    two.done(json!({"do": "add_desk", "code": pass["link"]}));
    let known = one.done(json!({"do": "passes", "desk": desk}))["passes"][0].clone();
    assert_eq!((&known["note"], &known["used"]), (&json!("Two"), &json!(1)));
    let room = one.done(json!({"do": "create_room", "name": "home"}))["room"].clone();
    one.done(json!({"do": "rules", "room": room, "invite": "members"}));
    let link = one.done(json!({"do": "invite", "room": room, "label": "", "hours": 24}))["link"].clone();
    assert_eq!(two.done(json!({"do": "join", "code": link}))["room"], room);

    for file in [
        "device.key",
        &format!("owner-{}.key", desk.as_str().unwrap()),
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
