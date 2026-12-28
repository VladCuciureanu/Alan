//! Writing files: private keys are readable by their owner only from the moment the file exists, and a file
//! that is replaced is either the old or the new one, never a part.

use anyhow::{Context, Result};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

/// Creates a file that must not exist yet.
pub fn create(path: &Path, content: &str, secret: bool) -> Result<()> {
    let open = if secret {
        create_secret(path)
    } else {
        File::create_new(path)
    };
    let mut file = open.with_context(|| format!("cannot create {}", path.display()))?;
    let written = file.write_all(content.as_bytes()).and_then(|()| file.sync_all());
    drop(file);
    if written.is_err() {
        let _ = fs::remove_file(path);
    }
    written.with_context(|| format!("cannot write {}", path.display()))
}

/// Creates or replaces a file that holds a private key.
pub fn replace_secret(path: &Path, content: &str) -> Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(format!(".{}.tmp", crate::random_hex()?));
    let temp = Path::new(&temp);
    create(temp, content, true)?;
    let renamed = fs::rename(temp, path);
    if renamed.is_err() {
        let _ = fs::remove_file(temp);
    }
    renamed.with_context(|| format!("cannot replace {}", path.display()))
}

#[cfg(unix)]
fn create_secret(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

#[cfg(windows)]
fn create_secret(path: &Path) -> std::io::Result<File> {
    use std::io::Error;
    use std::os::windows::{ffi::OsStrExt, io::FromRawHandle};
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::{CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL};

    // P: nothing is inherited from the folder. SY = SYSTEM, BA = Administrators.
    let sddl = format!("D:P(A;;FA;;;{})(A;;FA;;;SY)(A;;FA;;;BA)", current_user_sid()?);
    let sddl: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut descriptor = null_mut();
    // SAFETY: both strings end in NUL; the descriptor is used before it is freed; the handle is ours alone.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(Error::last_os_error());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let handle = CreateFileW(
            wide.as_ptr(),
            GENERIC_WRITE,
            0,
            &attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        );
        let error = Error::last_os_error();
        LocalFree(descriptor);
        if handle == INVALID_HANDLE_VALUE {
            Err(error)
        } else {
            Ok(File::from_raw_handle(handle))
        }
    }
}

#[cfg(windows)]
fn current_user_sid() -> std::io::Result<String> {
    use std::io::Error;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    // SAFETY: the buffer is aligned and larger than TOKEN_USER with the longest SID (68 bytes); Windows returns
    // a NUL-terminated string that is copied before it is freed.
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(Error::last_os_error());
        }
        let mut buffer = [0u64; 32];
        let mut used = 0;
        let size = size_of_val(&buffer) as u32;
        let done = GetTokenInformation(token, TokenUser, buffer.as_mut_ptr().cast(), size, &mut used);
        let error = Error::last_os_error();
        CloseHandle(token);
        if done == 0 {
            return Err(error);
        }
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut text = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return Err(Error::last_os_error());
        }
        let length = (0..).take_while(|&i| *text.add(i) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        LocalFree(text.cast());
        Ok(sid)
    }
}
