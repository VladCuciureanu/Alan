//! Small pieces that several parts need: text, accounts and access rights.

use std::{ffi::c_void, path::PathBuf};

use anyhow::{Context, Result};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_USER, TokenUser,
        },
        System::{
            Com::CoTaskMemFree,
            RemoteDesktop::{
                WTS_CURRENT_SERVER_HANDLE, WTS_SESSION_INFOW, WTSActive, WTSEnumerateSessionsW,
                WTSFreeMemory, WTSGetActiveConsoleSessionId, WTSQueryUserToken,
            },
        },
        UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    },
    core::{GUID, HSTRING, PWSTR},
};

/// Closes a handle.
pub struct Handle(pub HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and open.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Access rights, written as SDDL.
pub struct Rights(PSECURITY_DESCRIPTOR);

// SAFETY: never changed after its creation.
unsafe impl Send for Rights {}
unsafe impl Sync for Rights {}

impl Rights {
    pub fn parse(sddl: &str) -> Result<Self> {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: `descriptor` receives memory that `drop` frees.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(sddl),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )
        }
        .with_context(|| format!("access rights {sddl}"))?;
        Ok(Rights(descriptor))
    }

    pub fn descriptor(&self) -> PSECURITY_DESCRIPTOR {
        self.0
    }

    /// Valid as long as `self`.
    pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: false.into(),
        }
    }
}

impl Drop for Rights {
    fn drop(&mut self) {
        // SAFETY: allocated by Windows for us.
        unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}

/// Copies a text that Windows allocated with LocalAlloc, and frees it.
///
/// # Safety
/// `text` is such a text, and not used afterwards.
pub unsafe fn take_text(text: PWSTR) -> Result<String> {
    let copy = unsafe { text.to_string() };
    unsafe { LocalFree(Some(HLOCAL(text.0.cast::<c_void>()))) };
    Ok(copy?)
}

/// The account that a token belongs to, as `S-1-5-...`.
pub fn account_of(token: HANDLE) -> Result<String> {
    // Aligned for TOKEN_USER; a SID has at most 68 bytes.
    let mut buffer = [0u64; 32];
    let mut length = 0;
    // SAFETY: the buffer has the size that is given, and outlives the pointer into it.
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut length,
        )?;
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        take_text(text)
    }
}

/// Whoever sits at this computer now: the console's session if somebody is signed in there, else an active remote
/// one. `None` at the sign-in screen. Only SYSTEM may ask.
pub fn active_user() -> Option<String> {
    active_sessions().into_iter().find_map(|session| {
        let mut token = HANDLE::default();
        // SAFETY: the token is closed by `Handle`.
        unsafe { WTSQueryUserToken(session, &mut token) }.ok()?;
        account_of(Handle(token).0).ok()
    })
}

/// The console's first.
pub fn active_sessions() -> Vec<u32> {
    let mut list: *mut WTS_SESSION_INFOW = std::ptr::null_mut();
    let mut count = 0;
    // SAFETY: Windows fills `count` entries, which are copied before they are freed.
    let mut active: Vec<u32> = unsafe {
        if WTSEnumerateSessionsW(Some(WTS_CURRENT_SERVER_HANDLE), 0, 1, &mut list, &mut count).is_err() {
            return Vec::new();
        }
        let all = std::slice::from_raw_parts(list, count as usize);
        let active = all.iter().filter(|s| s.State == WTSActive).map(|s| s.SessionId);
        let active = active.collect();
        WTSFreeMemory(list.cast());
        active
    };
    // SAFETY: no arguments.
    let console = unsafe { WTSGetActiveConsoleSessionId() };
    active.sort_by_key(|id| *id != console);
    active
}

pub fn known_folder(id: &GUID) -> Result<PathBuf> {
    // SAFETY: the text is freed after it was copied.
    unsafe {
        let text = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)?;
        let path = text.to_string();
        CoTaskMemFree(Some(text.0.cast()));
        Ok(path?.into())
    }
}

#[cfg(any(test, debug_assertions))]
pub fn this_user() -> Result<String> {
    use windows::Win32::{
        Security::TOKEN_QUERY,
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    let mut token = HANDLE::default();
    // SAFETY: the token is closed by `Handle`.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)? };
    account_of(Handle(token).0)
}

/// Tests mostly run as an ordinary user, but GitHub's machines give admin rights to everything.
#[cfg(test)]
pub fn tests_are_elevated() -> bool {
    std::env::var_os("ALAN_TEST_ELEVATED").is_some()
}
