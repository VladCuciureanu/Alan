//! The service as Windows sees it: its entry, its rights, and being started and stopped.

use std::{
    path::Path,
    sync::OnceLock,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use tokio::sync::watch;
use windows::{
    Win32::{
        Foundation::{
            ERROR_CALL_NOT_IMPLEMENTED, ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_EXISTS,
            ERROR_SERVICE_MARKED_FOR_DELETE, ERROR_SERVICE_NOT_ACTIVE, ERROR_SERVICE_SPECIFIC_ERROR,
            NO_ERROR,
        },
        Security::DACL_SECURITY_INFORMATION,
        System::EventLog::{DeregisterEventSource, EVENTLOG_ERROR_TYPE, RegisterEventSourceW, ReportEventW},
        System::Services::{
            ChangeServiceConfig2W, ChangeServiceConfigW, CloseServiceHandle, ControlService, CreateServiceW,
            DeleteService, ENUM_SERVICE_TYPE, OpenSCManagerW, OpenServiceW, QueryServiceStatus,
            RegisterServiceCtrlHandlerExW, SC_ACTION, SC_ACTION_NONE, SC_ACTION_RESTART, SC_HANDLE,
            SC_MANAGER_CONNECT, SC_MANAGER_CREATE_SERVICE, SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP,
            SERVICE_ALL_ACCESS, SERVICE_CHANGE_CONFIG, SERVICE_CONFIG_DESCRIPTION,
            SERVICE_CONFIG_FAILURE_ACTIONS, SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SHUTDOWN,
            SERVICE_CONTROL_STOP, SERVICE_DEMAND_START, SERVICE_DESCRIPTIONW, SERVICE_DISABLED,
            SERVICE_ERROR, SERVICE_ERROR_NORMAL, SERVICE_FAILURE_ACTIONSW, SERVICE_NO_CHANGE,
            SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START_TYPE, SERVICE_STATUS,
            SERVICE_STATUS_CURRENT_STATE, SERVICE_STATUS_HANDLE, SERVICE_STOP, SERVICE_STOP_PENDING,
            SERVICE_STOPPED, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS, SetServiceObjectSecurity,
            SetServiceStatus, StartServiceCtrlDispatcherW,
        },
    },
    core::{HSTRING, PCWSTR, PWSTR, w},
};

use crate::{run, win::Rights};

const NAME: PCWSTR = w!("Alan");
/// SYSTEM and administrators as usual. Whoever sits at this computer may ask for configuration (CC) and status (LC),
/// and start it (RP); not stop or change it.
const RIGHTS: &str = "D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCRP;;;IU)";
const PATIENCE: Duration = Duration::from_secs(20);

static STATUS: OnceLock<isize> = OnceLock::new();
static STOP: OnceLock<watch::Sender<bool>> = OnceLock::new();

/// Called when Windows starts the program as a service. Returns when the service has ended.
pub fn dispatch() -> Result<()> {
    let mut name: Vec<u16> = "Alan\0".encode_utf16().collect();
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: PWSTR(name.as_mut_ptr()),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: the table ends with an empty entry and outlives the call.
    unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }.context("only Windows can start this")
}

extern "system" fn service_main(_: u32, _: *mut PWSTR) {
    let (stop, stopped) = watch::channel(false);
    let _ = STOP.set(stop);
    // SAFETY: `control` lives as long as the program.
    let Ok(handle) = (unsafe { RegisterServiceCtrlHandlerExW(NAME, Some(control), None) }) else {
        return;
    };
    let _ = STATUS.set(handle.0 as isize);
    report(SERVICE_RUNNING, 0);
    let result = std::panic::catch_unwind(|| run::service(stopped));
    if let Ok(Err(e)) = &result {
        // Our own log may be what does not work.
        tell_windows(&format!("Alan's service ended: {e:#}"));
    }
    // Rules must not stay because of an error on the way.
    run::clean();
    report(SERVICE_STOPPED, if matches!(result, Ok(Ok(()))) { 0 } else { 1 });
}

/// Shown by Windows' Event Viewer under "Application".
fn tell_windows(text: &str) {
    let text = HSTRING::from(text);
    // SAFETY: the strings outlive the calls, and the source is closed.
    unsafe {
        if let Ok(log) = RegisterEventSourceW(None, NAME) {
            let _ = ReportEventW(
                log,
                EVENTLOG_ERROR_TYPE,
                0,
                1,
                None,
                0,
                Some(&[PCWSTR(text.as_ptr())]),
                None,
            );
            let _ = DeregisterEventSource(log);
        }
    }
}

extern "system" fn control(code: u32, _: u32, _: *mut std::ffi::c_void, _: *mut std::ffi::c_void) -> u32 {
    match code {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            report(SERVICE_STOP_PENDING, 0);
            if let Some(stop) = STOP.get() {
                stop.send_replace(true);
            }
            NO_ERROR.0
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR.0,
        _ => ERROR_CALL_NOT_IMPLEMENTED.0,
    }
}

fn report(state: SERVICE_STATUS_CURRENT_STATE, error: u32) {
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        },
        dwWin32ExitCode: if error == 0 {
            NO_ERROR.0
        } else {
            ERROR_SERVICE_SPECIFIC_ERROR.0
        },
        dwServiceSpecificExitCode: error,
        dwCheckPoint: 0,
        dwWaitHint: if state == SERVICE_STOP_PENDING { 10_000 } else { 0 },
    };
    if let Some(handle) = STATUS.get() {
        // SAFETY: the handle that Windows gave us.
        unsafe {
            let _ = SetServiceStatus(SERVICE_STATUS_HANDLE(*handle as *mut _), &status);
        }
    }
}

struct Opened(SC_HANDLE);

impl Drop for Opened {
    fn drop(&mut self) {
        // SAFETY: open, and ours.
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn manager(access: u32) -> Result<Opened> {
    // SAFETY: no pointers.
    let manager = unsafe { OpenSCManagerW(None, None, access) };
    Ok(Opened(manager.context("no access to Windows' services")?))
}

/// `None` when it is not installed.
fn find(access: u32) -> Result<Option<Opened>> {
    let manager = manager(SC_MANAGER_CONNECT)?;
    // SAFETY: the name is a constant.
    match unsafe { OpenServiceW(manager.0, NAME, access) } {
        Ok(service) => Ok(Some(Opened(service))),
        Err(e) if e.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => Ok(None),
        Err(e) => Err(e).context("no access to Alan's service"),
    }
}

/// Creates the service for `program`, or puts right the one that exists.
pub fn install(program: &Path) -> Result<()> {
    let manager = manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
    let command = HSTRING::from(command(program)?);
    let start = Instant::now();
    // SAFETY: all strings and structures outlive the calls.
    unsafe {
        let service = loop {
            let made = CreateServiceW(
                manager.0,
                NAME,
                w!("Alan"),
                SERVICE_ALL_ACCESS,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_DEMAND_START,
                SERVICE_ERROR_NORMAL,
                &command,
                None,
                None,
                None,
                None,
                None,
            );
            match made {
                Ok(service) => break Opened(service),
                Err(e) if e.code() == ERROR_SERVICE_EXISTS.to_hresult() => {
                    let service = find(SERVICE_ALL_ACCESS)?.context("the service disappeared")?;
                    ChangeServiceConfigW(
                        service.0,
                        SERVICE_WIN32_OWN_PROCESS,
                        SERVICE_DEMAND_START,
                        SERVICE_ERROR_NORMAL,
                        &command,
                        None,
                        None,
                        None,
                        w!("LocalSystem"),
                        None,
                        w!("Alan"),
                    )?;
                    break service;
                }
                // An uninstalled one is still open in some program.
                Err(e)
                    if e.code() == ERROR_SERVICE_MARKED_FOR_DELETE.to_hresult()
                        && start.elapsed() < PATIENCE =>
                {
                    std::thread::sleep(Duration::from_millis(500));
                }
                Err(e) => return Err(e).context("cannot create the service"),
            }
        };
        let rights = Rights::parse(RIGHTS)?;
        SetServiceObjectSecurity(service.0, DACL_SECURITY_INFORMATION, rights.descriptor())?;
        let mut text: Vec<u16> = "Private network for friends. Runs only while the app Alan is open.\0"
            .encode_utf16()
            .collect();
        let description = SERVICE_DESCRIPTIONW {
            lpDescription: PWSTR(text.as_mut_ptr()),
        };
        ChangeServiceConfig2W(
            service.0,
            SERVICE_CONFIG_DESCRIPTION,
            Some((&raw const description).cast()),
        )?;
        // After a crash it runs once more, only to clean up: without a client it ends by itself.
        let again = |kind, delay| SC_ACTION {
            Type: kind,
            Delay: delay,
        };
        let mut actions = [
            again(SC_ACTION_RESTART, 1000),
            again(SC_ACTION_RESTART, 1000),
            again(SC_ACTION_NONE, 0),
        ];
        let failure = SERVICE_FAILURE_ACTIONSW {
            dwResetPeriod: 600,
            cActions: actions.len() as u32,
            lpsaActions: actions.as_mut_ptr(),
            ..Default::default()
        };
        ChangeServiceConfig2W(
            service.0,
            SERVICE_CONFIG_FAILURE_ACTIONS,
            Some((&raw const failure).cast()),
        )?;
    }
    Ok(())
}

/// In quotes, so that no `C:\Program.exe` is started in its place.
fn command(program: &Path) -> Result<String> {
    let program = program.to_str().context("the path is no text")?;
    Ok(format!("\"{program}\" service"))
}

/// Stops it, and keeps everybody from starting it again until `install` allows that. If it does not stop, it stays
/// usable. Nothing to do if it is not installed.
pub fn stop() -> Result<()> {
    let Some(service) = find(SERVICE_STOP | SERVICE_QUERY_STATUS | SERVICE_CHANGE_CONFIG)? else {
        return Ok(());
    };
    set_start(&service, SERVICE_DISABLED)?;
    let stopped = wait_for_stop(&service);
    if stopped.is_err() {
        set_start(&service, SERVICE_DEMAND_START)?;
    }
    stopped
}

fn set_start(service: &Opened, start: SERVICE_START_TYPE) -> Result<()> {
    // SAFETY: an open handle, and no strings.
    unsafe {
        ChangeServiceConfigW(
            service.0,
            ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
            start,
            SERVICE_ERROR(SERVICE_NO_CHANGE),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
    }
    .context("cannot change who may start the service")
}

fn wait_for_stop(service: &Opened) -> Result<()> {
    let mut status = SERVICE_STATUS::default();
    let start = Instant::now();
    while start.elapsed() < PATIENCE {
        // Again and again: one that is just starting does not listen yet.
        // SAFETY: an open handle, and room for the answer.
        match unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) } {
            Err(e) if e.code() == ERROR_SERVICE_NOT_ACTIVE.to_hresult() => return Ok(()),
            _ => {}
        }
        // SAFETY: as above.
        unsafe { QueryServiceStatus(service.0, &mut status)? };
        if status.dwCurrentState == SERVICE_STOPPED {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    bail!("the service does not stop")
}

pub fn remove() -> Result<()> {
    if let Some(service) = find(SERVICE_ALL_ACCESS)? {
        // SAFETY: an open handle.
        unsafe { DeleteService(service.0) }.context("cannot remove the service")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_in_quotes() {
        let command = command(Path::new(r"C:\Program Files\Alan\alan-service.exe")).unwrap();
        assert_eq!(command, r#""C:\Program Files\Alan\alan-service.exe" service"#);
    }

    #[test]
    fn users_may_start_and_look_but_not_change() {
        Rights::parse(RIGHTS).unwrap();
        let users = RIGHTS.split('(').find(|entry| entry.ends_with(";IU)")).unwrap();
        // WP stops, DC changes the configuration, WD and WO take it over, SD deletes.
        assert_eq!(users, "A;;CCLCRP;;;IU)");
    }
}
