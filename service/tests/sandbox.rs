//! What a process in the sandbox can and cannot do. Each attack also runs outside of it, where it works: otherwise its
//! failure would prove nothing. Without admin rights, so the account is this user's; see `Account::ThisUser`.
#![cfg(all(windows, debug_assertions))]

use std::{
    fs,
    io::{BufRead, BufReader},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const PROGRAM: &str = env!("CARGO_BIN_EXE_alan-service");
const DENIED: &str = "0x80070005";

/// What the trial says, inside the sandbox or outside.
fn trial(place: &str, what: &[&str]) -> String {
    let output = Command::new(PROGRAM)
        .args(["trial", place])
        .args(what)
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    let errors = String::from_utf8_lossy(&output.stderr);
    let answer = text
        .lines()
        .last()
        .filter(|l| l.starts_with("done: ") || l.starts_with("failed: "));
    answer
        .unwrap_or_else(|| panic!("{what:?} said nothing: {text}{errors} {}", output.status))
        .into()
}

fn works(what: &[&str]) {
    for place in ["free", "user"] {
        let said = trial(place, what);
        assert!(said.starts_with("done: "), "{place} {what:?}: {said}");
    }
}

fn is_denied(what: &[&str]) {
    let free = trial("free", what);
    assert!(free.starts_with("done: "), "outside: {what:?}: {free}");
    let inside = trial("user", what);
    let denied = inside.contains(DENIED) || inside.contains("os error 5)");
    assert!(inside.starts_with("failed: ") && denied, "{what:?}: {inside}");
}

fn icacls(path: &Path, rights: &[&str]) {
    let done = Command::new("icacls")
        .arg(path)
        .args(rights)
        .stdout(Stdio::null())
        .status();
    assert!(done.unwrap().success());
}

/// Open to this user only, as the service's folder is to SYSTEM and administrators.
fn closed_folder() -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    let user = format!(
        r"{}\{}",
        std::env::var("USERDOMAIN").unwrap(),
        std::env::var("USERNAME").unwrap()
    );
    icacls(
        folder.path(),
        &["/inheritance:r", "/grant:r", &format!("{user}:(OI)(CI)F")],
    );
    fs::write(folder.path().join("device.key"), "secret").unwrap();
    folder
}

#[test]
fn keys_cannot_be_read_or_replaced() {
    let folder = closed_folder();
    let file = |name| folder.path().join(name).to_str().unwrap().to_owned();
    is_denied(&["read", &file("device.key")]);
    is_denied(&["write", &file("device.key")]);
    is_denied(&["write", &file("new.key")]);
}

/// The groups let it read what everybody may read, but low integrity lets it write nothing of that.
#[test]
fn what_everybody_may_write_stays_as_it_is() {
    let folder = tempfile::tempdir().unwrap();
    icacls(folder.path(), &["/grant", "*S-1-1-0:(OI)(CI)F"]);
    let file = folder.path().join("file");
    fs::write(&file, "text").unwrap();
    let file = file.to_str().unwrap();
    works(&["read", file]);
    is_denied(&["write", file]);
}

#[test]
fn the_part_with_rights_cannot_be_opened() {
    const VM_READ: &str = "16";
    const DUP_HANDLE: &str = "64";
    const TERMINATE: &str = "1";
    const QUERY_LIMITED: &str = "4096";
    let us = std::process::id().to_string();
    for rights in [VM_READ, DUP_HANDLE, TERMINATE, QUERY_LIMITED] {
        // Its own parent, and another program of the same user.
        is_denied(&["open-process", &us, rights]);
        let parent = trial("user", &["open-process", "PARENT", rights]);
        assert!(
            parent.starts_with("failed: ") && parent.contains(DENIED),
            "{parent}"
        );
    }
}

#[test]
fn the_registry_cannot_be_changed() {
    is_denied(&["registry", "user", "Software"]);
    is_denied(&["registry", "user", "Environment"]);
    // This user may not do that either; that LocalService cannot is for a test as SYSTEM.
    let machine = trial(
        "user",
        &[
            "registry",
            "machine",
            r"SYSTEM\CurrentControlSet\Services\Dnscache\Parameters",
        ],
    );
    assert!(machine.starts_with("failed: "), "{machine}");
}

#[test]
fn no_program_can_be_started() {
    let system = std::env::var("SystemRoot").unwrap();
    let shell = format!(r"{system}\System32\cmd.exe");
    works(&["read", &shell]);
    assert_eq!(trial("free", &["start", &shell]), "done: 7");
    let inside = trial("user", &["start", &shell]);
    assert!(inside.starts_with("failed: "), "{inside}");
}

/// The trial makes this program's file inheritable in both cases. It starts with "MZ".
#[test]
fn only_listed_handles_are_passed_on() {
    assert_eq!(trial("user", &["handle", "LISTED"]), "done: MZ");
    let output = Command::new(PROGRAM)
        .args(["trial", "user", "handle", "UNLISTED"])
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    // The policy about wrong handles may end the process before it can answer.
    assert!(!text.contains("done: "), "{text}");
    assert!(text.contains("failed: ") || !output.status.success(), "{text}");
}

#[test]
fn it_ends_when_the_part_with_rights_crashes() {
    let mut parent = Command::new(PROGRAM);
    let mut parent = parent
        .args(["trial", "user", "sleep"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(parent.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let child = line.split(' ').next().unwrap();
    let runs = || trial("free", &["open-process", child, "4096"]).starts_with("done: ");
    assert!(runs());
    parent.kill().unwrap();
    parent.wait().unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    while runs() {
        assert!(Instant::now() < end, "it goes on alone");
    }
}

#[test]
fn the_network_works() {
    works(&["udp"]);
    works(&["tcp"]);
    works(&["interfaces"]);
}

/// Asks Alan's real control service, and connects to iroh's free relays.
#[test]
#[ignore = "needs the internet"]
fn the_internet_works() {
    works(&["https", "https://desk.example.com"]);
    works(&["iroh"]);
}
