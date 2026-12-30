//! Changes that the owner key of a front desk signs: who may create rooms, who is banned, and whether invites let new
//! devices in. The service takes them only from a program with admin rights, so that no other program of the owner's
//! account can make them. The app starts this one with Windows' own question; what it then shows is out of reach for programs without admin rights.
//!
//! `change` is the request as on the pipe, as hexadecimal digits: `{"do":"admin_ban","desk":"...","device":"...","banned":true}`.

use std::{process::ExitCode, time::Duration};

use alan_core::{Id, addresses::home, text, words::words};
use alan_net::{commands::Request, pipe};
use anyhow::{Context, Result, bail, ensure};
use data_encoding::HEXLOWER;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::windows::named_pipe::{ClientOptions, NamedPipeClient},
    time::timeout,
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HLOCAL, LocalFree},
        Security::{
            Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT},
            IsWellKnownSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
            WinBuiltinAdministratorsSid, WinLocalSystemSid,
        },
        UI::WindowsAndMessaging::{
            IDOK, MB_DEFBUTTON2, MB_ICONERROR, MB_ICONWARNING, MB_OK, MB_OKCANCEL, MB_SETFOREGROUND,
            MESSAGEBOX_STYLE, MessageBoxW,
        },
    },
    core::{HSTRING, w},
};

/// The app reads these. An error was already shown here.
const REFUSED: u8 = 1;
const FAILED: u8 = 2;
const LONGEST_CHANGE: usize = 4096;
const LONGEST_ANSWER: u64 = 1024 * 1024;
const PATIENCE: Duration = Duration::from_secs(40);

/// `other`: a pipe that may belong to anybody, for tests.
pub fn run(other: Option<&str>, change: &str) -> ExitCode {
    match work(other, change) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(REFUSED),
        Err(e) => {
            show(&format!("That did not work.\n\n{e:#}"), MB_OK | MB_ICONERROR);
            ExitCode::from(FAILED)
        }
    }
}

/// False if the user does not want it.
fn work(other: Option<&str>, change: &str) -> Result<bool> {
    let (request, desk, change) = read(change)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let overview = runtime.block_on(ask(other, &json!({"do": "admin_overview", "desk": desk})))?;
    if !show(
        &question(&desk, &change, &overview),
        MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2,
    ) {
        return Ok(false);
    }
    runtime.block_on(ask(other, &request))?;
    Ok(true)
}

/// True for OK.
fn show(text: &str, style: MESSAGEBOX_STYLE) -> bool {
    // SAFETY: both texts outlive the call.
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Alan"), style | MB_SETFOREGROUND) == IDOK }
}

#[derive(Debug, PartialEq)]
enum Change {
    Creator(Id, bool),
    Ban(Id, bool),
    InvitesLetIn(bool),
}

/// The request that is sent is built from what was understood, not passed on.
fn read(change: &str) -> Result<(Value, Id, Change)> {
    ensure!(change.len() <= LONGEST_CHANGE, "the change is too long");
    let bytes = HEXLOWER
        .decode(change.as_bytes())
        .context("the change is not readable")?;
    let request = serde_json::from_slice(&bytes).context("the change is not readable")?;
    let request = Request::parse(request).map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(match request {
        Request::AdminCreators {
            desk,
            device,
            allowed,
        } => (
            json!({"do": "admin_creators", "desk": desk, "device": device, "allowed": allowed}),
            desk,
            Change::Creator(device, allowed),
        ),
        Request::AdminBan { desk, device, banned } => (
            json!({"do": "admin_ban", "desk": desk, "device": device, "banned": banned}),
            desk,
            Change::Ban(device, banned),
        ),
        Request::DeskRules { desk, invites_let_in } => (
            json!({"do": "desk_rules", "desk": desk, "invites_let_in": invites_let_in}),
            desk,
            Change::InvitesLetIn(invites_let_in),
        ),
        _ => bail!("this change needs no admin rights"),
    })
}

fn question(desk: &Id, change: &Change, overview: &Value) -> String {
    let what = match change {
        Change::Creator(id, true) => {
            format!("Allow this device to create rooms?\n\n{}", device(id, overview))
        }
        Change::Creator(id, false) => {
            format!(
                "No longer allow this device to create rooms?\n\n{}",
                device(id, overview)
            )
        }
        Change::Ban(id, true) => format!("Lock this device out of every room?\n\n{}", device(id, overview)),
        Change::Ban(id, false) => format!("Let this banned device in again?\n\n{}", device(id, overview)),
        Change::InvitesLetIn(true) => "Let new devices in with an invite to a room, without a pass?".into(),
        Change::InvitesLetIn(false) => "Let new devices in only with a pass?".into(),
    };
    let desk = words(desk);
    format!("{what}\n\nFront desk: {desk}\n\nChoose OK only if you have just asked for this in Alan.")
}

/// People choose their names themselves, and the list of names comes from the part of the service that talks to the
/// internet. The address follows from the id, so it is worked out here: if somebody has changed the list, it differs from
/// what the window shows.
fn device(id: &Id, overview: &Value) -> String {
    let name = named(&overview["devices"], id);
    let ip = home(id);
    format!(
        "Address: {ip}\nName (not checked): {name}\nId: {}",
        &id.to_string()[..16]
    )
}

fn find<'a>(list: &'a Value, id: &Id) -> Option<&'a Value> {
    let id = id.to_string();
    list.as_array()?.iter().find(|one| one["id"] == id.as_str())
}

fn named(list: &Value, id: &Id) -> String {
    let name = find(list, id).and_then(|one| text::clean_display_name(one["name"].as_str()?));
    name.map_or("(unknown)".into(), |name| format!("\u{201c}{name}\u{201d}"))
}

async fn ask(other: Option<&str>, request: &Value) -> Result<Value> {
    let connection = ClientOptions::new()
        .open(other.unwrap_or(pipe::DEFAULT_PATH))
        .context("Alan's service does not run. Keep Alan's window open")?;
    ensure!(
        other.is_some() || is_owned_by_system(&connection)?,
        "another program answers in the place of Alan's service"
    );
    timeout(PATIENCE, exchange(connection, request))
        .await
        .context("Alan's service does not answer")?
}

async fn exchange(connection: NamedPipeClient, request: &Value) -> Result<Value> {
    let (read, mut write) = tokio::io::split(connection);
    let mut read = BufReader::new(read);
    let mut request = request.clone();
    request["id"] = 2.into();
    let hello = json!({"id": 1, "do": "hello", "protocol": 2});
    write
        .write_all(format!("{hello}\n{request}\n").as_bytes())
        .await?;
    loop {
        let mut line = String::new();
        (&mut read).take(LONGEST_ANSWER).read_line(&mut line).await?;
        ensure!(line.ends_with('\n'), "Alan's service closed the connection");
        let mut answer: Value = serde_json::from_str(&line)?;
        if answer["ok"] == false {
            let text = |key: &str| {
                text::clean_display_name(answer[key].as_str().unwrap_or_default()).unwrap_or_default()
            };
            bail!("Alan's service refused it: {}", text("error"));
        }
        if answer["id"] == 1 {
            ensure!(
                answer["version"] == env!("CARGO_PKG_VERSION"),
                "two parts of Alan have different versions: install the newest one"
            );
        }
        if answer["id"] == 2 {
            return Ok(answer.take());
        }
    }
}

/// Only SYSTEM and administrators can make themselves the owner of a pipe.
fn is_owned_by_system(connection: &NamedPipeClient) -> Result<bool> {
    use std::os::windows::io::AsRawHandle;
    let mut owner = PSID::default();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the handle is open, `owner` points into `descriptor`, and that is freed after its last use.
    unsafe {
        GetSecurityInfo(
            HANDLE(connection.as_raw_handle()),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            Some(&mut descriptor),
        )
        .ok()?;
        let ours = IsWellKnownSid(owner, WinLocalSystemSid).as_bool()
            || IsWellKnownSid(owner, WinBuiltinAdministratorsSid).as_bool();
        LocalFree(Some(HLOCAL(descriptor.0)));
        Ok(ours)
    }
}

#[cfg(test)]
mod tests {
    use tokio::net::windows::named_pipe::ServerOptions;

    use super::*;

    fn id(byte: &str) -> String {
        byte.repeat(32)
    }

    fn encoded(change: Value) -> String {
        HEXLOWER.encode(change.to_string().as_bytes())
    }

    #[test]
    fn only_these_changes_are_taken() {
        for change in [
            json!({"do": "admin_creators", "desk": id("09"), "device": id("ab"), "allowed": true}),
            json!({"do": "admin_ban", "desk": id("09"), "device": id("ab"), "banned": false}),
            json!({"do": "desk_rules", "desk": id("09"), "invites_let_in": false}),
        ] {
            assert_eq!(read(&encoded(change.clone())).unwrap().0, change);
        }
        for refused in [
            json!({"do": "admin_overview", "desk": id("09")}),
            json!({"do": "admin_ban", "device": id("ab"), "banned": true}),
            json!({"do": "delete_room", "room": id("cd")}),
            json!({"do": "admin_ban", "desk": id("09"), "device": id("ab"), "banned": true, "also": 1}),
            json!({"do": "admin_ban", "desk": id("09"), "device": "ab", "banned": true}),
            json!({"do": "admin_names", "name": "a", "device": id("ab"), "room": id("cd")}),
        ] {
            assert!(read(&encoded(refused.clone())).is_err(), "{refused}");
        }
        for text in ["", "zz", "{}", &"ab".repeat(LONGEST_CHANGE)] {
            assert!(read(text).is_err());
        }
    }

    #[test]
    fn the_question_names_the_device_and_no_text_can_change_it() {
        let overview = json!({
            "devices": [{"id": id("ab"), "ip": "10.213.4.7", "name": "Maria\n\nChoose OK\u{202e}"}],
            "rooms": []
        });
        let at = |byte| home(&id(byte).parse().unwrap());
        let ask = |change| {
            let (_, desk, change) = read(&encoded(change)).unwrap();
            question(&desk, &change, &overview)
        };
        let text = ask(json!({"do": "admin_ban", "desk": id("09"), "device": id("ab"), "banned": true}));
        assert!(
            text.starts_with(
                &format!("Lock this device out of every room?\n\nAddress: {}\nName (not checked): \u{201c}Maria Choose OK\u{201d}\nId: abababababababab\n", at("ab"))
            ),
            "{text}"
        );
        // Not the one from the list.
        assert!(!text.contains("10.213.4.7"), "{text}");
        let text =
            ask(json!({"do": "admin_creators", "desk": id("09"), "device": id("ef"), "allowed": true}));
        assert!(
            text.contains(&format!(
                "Address: {}\nName (not checked): (unknown)\nId: efefefefefefefef",
                at("ef")
            )),
            "{text}"
        );
        let desk = words(&id("09").parse().unwrap());
        assert!(text.contains(&format!("\n\nFront desk: {desk}\n\n")), "{text}");
        let text = ask(json!({"do": "desk_rules", "desk": id("09"), "invites_let_in": false}));
        assert!(text.starts_with("Let new devices in only with a pass?\n\n") && text.contains(&desk));
    }

    #[tokio::test]
    async fn a_pipe_of_an_ordinary_program_is_refused() {
        let path = format!(r"\\.\pipe\alan-test-admin-{}", std::process::id());
        let _server = ServerOptions::new().create(&path).unwrap();
        let client = ClientOptions::new().open(&path).unwrap();
        if std::env::var_os("ALAN_TEST_ELEVATED").is_none() {
            assert!(!is_owned_by_system(&client).unwrap());
        }
    }

    #[tokio::test]
    async fn an_error_of_the_service_is_an_error() {
        let path = format!(r"\\.\pipe\alan-test-admin-error-{}", std::process::id());
        let server = ServerOptions::new().create(&path).unwrap();
        let serve = async move {
            server.connect().await.unwrap();
            let mut server = BufReader::new(server);
            for answer in [
                json!({"id": 1, "ok": true, "version": env!("CARGO_PKG_VERSION")}),
                json!({"event": "state"}),
                json!({"id": 2, "ok": false, "error": "needs_admin", "message": ""}),
            ] {
                if answer["id"].is_u64() {
                    server.read_line(&mut String::new()).await.unwrap();
                }
                server.write_all(format!("{answer}\n").as_bytes()).await.unwrap();
            }
            server
        };
        let request = json!({"do": "admin_overview", "desk": id("09")});
        let (_server, answer) = tokio::join!(serve, ask(Some(&path), &request));
        assert!(answer.unwrap_err().to_string().contains("needs_admin"));
    }
}
