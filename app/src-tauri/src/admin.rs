//! Changes that the Alan key signs go to the service only from a program with admin rights. This one has none: it starts
//! `alan-service.exe admin`, for which Windows asks, and which shows the change once more before it sends it.

use tauri::{State, WebviewWindow};

use crate::Alan;
use crate::request::Request;
use crate::service::Failure;

fn is_admin_change(request: &Request) -> bool {
    matches!(
        request,
        Request::AdminCreators { .. } | Request::AdminBan { .. } | Request::DeskRules { .. }
    )
}

#[tauri::command]
pub async fn admin_change(
    change: Request,
    window: WebviewWindow,
    alan: State<'_, Alan>,
) -> Result<(), Failure> {
    if !is_admin_change(&change) {
        return Err(Failure::new("bad_request", "needs no admin rights"));
    }
    // Stand-ins do not ask for admin rights, and there is no such program for them.
    if crate::pipe::stand_in().is_some() {
        return crate::ask(&change, &alan).await.map(drop);
    }
    #[cfg(windows)]
    let owner = window.hwnd().map_or(0, |window| window.0 as isize);
    #[cfg(not(windows))]
    let owner = drop(window);
    tauri::async_runtime::spawn_blocking(move || {
        elevated::run(owner, "alan-service.exe", &arguments(&change))
    })
    .await
    .map_err(|e| Failure::new("admin_failed", e.to_string()))?
}

/// Hexadecimal digits need no quotes and mean nothing to Windows.
fn arguments(change: &Request) -> String {
    let json = serde_json::to_vec(change).expect("a request is JSON");
    let digits: String = json.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("admin {digits}")
}

#[cfg(not(windows))]
pub mod elevated {
    pub fn run(_: (), _: &str, _: &str) -> Result<(), super::Failure> {
        Err(super::Failure::new("needs_admin", "not made for this system yet"))
    }
}

#[cfg(windows)]
pub mod elevated {
    use std::io;
    use std::path::PathBuf;
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_ProgramFiles, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
        SHGetKnownFolderPath, ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    use super::Failure;

    /// Runs a program of Alan's with admin rights and waits for its end. 0 is success, and 1 that the user said no.
    pub fn run(owner: isize, name: &str, arguments: &str) -> Result<(), Failure> {
        let failed = |e: io::Error| Failure::new("admin_failed", e.to_string());
        let program = installed(name).map_err(failed)?;
        if !program.is_file() {
            return Err(Failure::new("service_missing", program.display().to_string()));
        }
        let code = match run_elevated(owner, &program, arguments) {
            Err(e) if e.raw_os_error() == Some(ERROR_CANCELLED as i32) => 1,
            other => other.map_err(failed)?,
        };
        match code {
            0 => Ok(()),
            1 => Err(Failure::new("not_changed", "the user did not want it")),
            // The other program has said why.
            _ => Err(Failure::new("admin_failed", "")),
        }
    }

    /// Where the installer puts it, and only administrators can write. Asked of Windows, not of the environment.
    pub fn installed(name: &str) -> io::Result<PathBuf> {
        let mut text = null_mut();
        // SAFETY: the text is a string of Windows, which is freed after it was copied.
        unsafe {
            let result = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, null_mut(), &mut text);
            let folder = (result == 0).then(|| {
                let length = (0..).take_while(|&n| *text.add(n) != 0).count();
                String::from_utf16_lossy(std::slice::from_raw_parts(text, length))
            });
            CoTaskMemFree(text.cast());
            let folder = folder.ok_or_else(|| io::Error::from_raw_os_error(result))?;
            Ok(PathBuf::from(folder).join("Alan").join(name))
        }
    }

    fn run_elevated(owner: isize, program: &std::path::Path, arguments: &str) -> io::Result<u32> {
        let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (verb, file) = (wide("runas"), wide(&program.to_string_lossy()));
        let folder = wide(&program.parent().unwrap().to_string_lossy());
        let arguments = wide(arguments);
        // SAFETY: all strings outlive the call, and the handle is closed once.
        unsafe {
            let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
            info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
            info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
            info.hwnd = owner as _;
            info.lpVerb = verb.as_ptr();
            info.lpFile = file.as_ptr();
            info.lpParameters = arguments.as_ptr();
            info.lpDirectory = folder.as_ptr();
            // Hides the console, not the question.
            info.nShow = SW_HIDE;
            let com = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
            let started = ShellExecuteExW(&mut info);
            let error = io::Error::last_os_error();
            if com >= 0 {
                CoUninitialize();
            }
            if started == 0 {
                return Err(error);
            }
            let mut code = 2;
            let ended = WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0
                && GetExitCodeProcess(info.hProcess, &mut code) != 0;
            let error = io::Error::last_os_error();
            CloseHandle(info.hProcess);
            if ended { Ok(code) } else { Err(error) }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_signed_changes_ask_for_admin_rights() {
        let is = |value| is_admin_change(&serde_json::from_value(value).unwrap());
        assert!(is(
            json!({"do": "admin_ban", "desk": "d", "device": "a", "banned": true})
        ));
        assert!(is(
            json!({"do": "admin_creators", "desk": "d", "device": "a", "allowed": true})
        ));
        assert!(is(
            json!({"do": "desk_rules", "desk": "d", "invites_let_in": false})
        ));
        assert!(!is(json!({"do": "admin_overview", "desk": "d"})));
        assert!(!is(json!({"do": "off"})));
    }

    #[test]
    fn arguments_have_no_quotes_or_spaces_of_others() {
        let change = Request::AdminBan {
            desk: "d".to_owned(),
            device: "\" & calc \\\" --forget".to_owned(),
            banned: true,
        };
        let arguments = arguments(&change);
        let digits = arguments.strip_prefix("admin ").unwrap();
        assert!(digits.bytes().all(|b| b.is_ascii_hexdigit()));
    }
}
