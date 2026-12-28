//! Opens the connection to the service, and starts the service if it is not running.

use std::io;

use tokio::io::{AsyncRead, AsyncWrite};

use crate::service::Failure;

pub trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

/// A stand-in for the service, or one that was started by hand, for development. It may belong to anybody.
#[cfg(debug_assertions)]
pub fn stand_in() -> Option<String> {
    std::env::var("ALAN_PIPE").ok()
}

/// A release build does not even contain the name of the variable.
#[cfg(not(debug_assertions))]
pub fn stand_in() -> Option<String> {
    None
}

fn failure(code: &str, error: impl ToString) -> Failure {
    Failure {
        code: code.into(),
        message: error.to_string(),
    }
}

#[cfg(windows)]
pub async fn open() -> Result<Box<dyn Stream>, Failure> {
    use std::time::{Duration, Instant};

    let stand_in = stand_in();
    let path = stand_in.as_deref().unwrap_or(r"\\.\pipe\alan");
    let patience = Instant::now() + Duration::from_secs(15);
    let mut started = stand_in.is_some();
    loop {
        match windows::open(path, stand_in.is_none()) {
            Ok(pipe) => return Ok(Box::new(pipe)),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                return Err(failure("service_untrusted", e));
            }
            Err(e) if windows::is_worth_waiting(&e) && Instant::now() < patience => {}
            Err(e) => return Err(failure("service_failed", e)),
        }
        if !started {
            windows::start_service().map_err(|e| {
                let missing = windows::is_not_installed(&e);
                failure(
                    if missing {
                        "service_missing"
                    } else {
                        "service_failed"
                    },
                    e,
                )
            })?;
            started = true;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

#[cfg(windows)]
mod windows {
    use std::io;
    use std::os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, IntoRawHandle},
    };
    use std::ptr::{null, null_mut};

    use tokio::net::windows::named_pipe::NamedPipeClient;
    use windows_sys::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST,
        LocalFree,
    };
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
    use windows_sys::Win32::Security::{
        IsWellKnownSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, WinBuiltinAdministratorsSid,
        WinLocalSystemSid,
    };
    use windows_sys::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, SC_MANAGER_CONNECT, SERVICE_START, StartServiceW,
    };

    /// Reading and writing, without the right to add an end to the pipe (4), which is part of GENERIC_WRITE. The service
    /// gives that to nobody: whoever has it can answer in the service's place.
    const RIGHTS: u32 = 0x12_019b;
    const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
    /// The server may identify us but not act in our name.
    const SECURITY_IDENTIFICATION: u32 = 0x1_0000;

    pub fn open(path: &str, check_owner: bool) -> io::Result<NamedPipeClient> {
        let file = std::fs::OpenOptions::new()
            .access_mode(RIGHTS)
            .custom_flags(FILE_FLAG_OVERLAPPED)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(path)?;
        // SAFETY: a pipe that was opened for overlapped use, and that nobody else holds.
        let pipe = unsafe { NamedPipeClient::from_raw_handle(file.into_raw_handle())? };
        if check_owner && !is_owned_by_system(&pipe)? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "another program answers in the service's place",
            ));
        }
        Ok(pipe)
    }

    /// Any program may create a pipe of our name, but only SYSTEM and administrators can make themselves its owner.
    /// What SYSTEM creates belongs to the administrators group unless the service asks for something else.
    pub fn is_owned_by_system(pipe: &NamedPipeClient) -> io::Result<bool> {
        let mut owner: PSID = null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: the handle is open for reading, `owner` points into `descriptor`, which is freed after its last use.
        unsafe {
            let error = GetSecurityInfo(
                pipe.as_raw_handle(),
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            );
            if error != 0 {
                return Err(io::Error::from_raw_os_error(error as i32));
            }
            let trusted = IsWellKnownSid(owner, WinLocalSystemSid) != 0
                || IsWellKnownSid(owner, WinBuiltinAdministratorsSid) != 0;
            LocalFree(descriptor);
            Ok(trusted)
        }
    }

    pub fn is_worth_waiting(error: &io::Error) -> bool {
        [ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY]
            .iter()
            .any(|code| error.raw_os_error() == Some(*code as i32))
    }

    pub fn is_not_installed(error: &io::Error) -> bool {
        error.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST as i32)
    }

    pub fn start_service() -> io::Result<()> {
        let name: Vec<u16> = "Alan\0".encode_utf16().collect();
        // SAFETY: plain calls with valid strings; both handles are closed, and errors are read before that.
        unsafe {
            let manager = OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT);
            if manager.is_null() {
                return Err(io::Error::last_os_error());
            }
            let service = OpenServiceW(manager, name.as_ptr(), SERVICE_START);
            let mut result = if service.is_null() || StartServiceW(service, 0, null()) == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            };
            if !service.is_null() {
                CloseServiceHandle(service);
            }
            CloseServiceHandle(manager);
            if matches!(&result, Err(e) if e.raw_os_error() == Some(ERROR_SERVICE_ALREADY_RUNNING as i32)) {
                result = Ok(());
            }
            result
        }
    }
}

#[cfg(unix)]
pub async fn open() -> Result<Box<dyn Stream>, Failure> {
    let stand_in = stand_in();
    let path = stand_in.as_deref().unwrap_or("/run/alan.sock");
    let socket = tokio::net::UnixStream::connect(path).await.map_err(|e| {
        let missing = matches!(
            e.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
        );
        failure(
            if missing {
                "service_missing"
            } else {
                "service_failed"
            },
            e,
        )
    })?;
    let owner = socket
        .peer_cred()
        .map_err(|e| failure("service_untrusted", e))?
        .uid();
    if stand_in.is_none() && owner != 0 {
        return Err(failure(
            "service_untrusted",
            "another program answers in the service's place",
        ));
    }
    Ok(Box::new(socket))
}

#[cfg(all(test, windows))]
mod tests {
    use tokio::net::windows::named_pipe::ServerOptions;

    use super::windows;

    #[tokio::test]
    async fn a_pipe_of_an_ordinary_program_is_refused() {
        let path = format!(r"\\.\pipe\alan-test-{}", std::process::id());
        let server = ServerOptions::new()
            .first_pipe_instance(true)
            .create(&path)
            .unwrap();
        let client = windows::open(&path, false).unwrap();
        if windows::is_owned_by_system(&client).unwrap() {
            return; // the test runs as an administrator
        }
        drop((client, server));

        let _server = ServerOptions::new().create(&path).unwrap();
        let error = windows::open(&path, true).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    }

    /// `cargo test --release` is what makes this worth something; `test/release.ts` tries the finished program.
    #[test]
    fn only_a_debug_build_takes_another_pipe() {
        // SAFETY: no other test reads or writes the environment.
        unsafe { std::env::set_var("ALAN_PIPE", r"\\.\pipe\alan-test-other") };
        assert_eq!(super::stand_in().is_some(), cfg!(debug_assertions));
    }

    #[test]
    fn a_missing_pipe_is_worth_waiting_for() {
        assert!(windows::is_worth_waiting(
            &windows::open(r"\\.\pipe\alan-test-nobody", true).unwrap_err()
        ));
    }
}
