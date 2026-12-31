//! Who is at the other end of the pipe.

use std::os::windows::io::AsRawHandle;

use tokio::net::windows::named_pipe::NamedPipeServer;
use windows::Win32::{
    Foundation::HANDLE,
    Security::{
        CheckTokenMembership, CreateWellKnownSid, PSID, RevertToSelf, TOKEN_QUERY, WELL_KNOWN_SID_TYPE,
        WinBuiltinAdministratorsSid,
    },
    System::{
        Pipes::ImpersonateNamedPipeClient,
        Threading::{GetCurrentThread, OpenThreadToken},
    },
};

use crate::win::Handle;

/// Whether it was opened by a program with admin rights. An administrator's ordinary programs have the group too, but
/// not enabled. False if Windows does not say, also for a program that did not fix its identity when it opened the pipe
/// (SECURITY_SQOS_PRESENT without SECURITY_CONTEXT_TRACKING).
pub fn is_admin(pipe: &NamedPipeServer) -> bool {
    has_group(pipe, WinBuiltinAdministratorsSid).unwrap_or(false)
}

fn has_group(pipe: &NamedPipeServer, group: WELL_KNOWN_SID_TYPE) -> windows::core::Result<bool> {
    // Aligned for a SID, which has at most 68 bytes.
    let mut sid = [0u32; 17];
    let mut length = size_of_val(&sid) as u32;
    let sid = PSID(sid.as_mut_ptr().cast());
    let token = token_of(pipe)?;
    let mut has = false.into();
    // SAFETY: the buffer has the size that is given, and outlives `sid`.
    unsafe {
        CreateWellKnownSid(group, None, Some(sid), &mut length)?;
        CheckTokenMembership(Some(token.0), sid, &mut has)?;
    }
    Ok(has.as_bool())
}

fn token_of(pipe: &NamedPipeServer) -> windows::core::Result<Handle> {
    /// Ends it in every case. A thread that stayed somebody else must not go on.
    struct Impersonation;
    impl Drop for Impersonation {
        fn drop(&mut self) {
            // SAFETY: no arguments.
            if unsafe { RevertToSelf() }.is_err() {
                std::process::abort();
            }
        }
    }
    let mut token = HANDLE::default();
    // SAFETY: the pipe is open, and nothing here waits, so this stays on one thread. `Handle` closes the token.
    unsafe {
        ImpersonateNamedPipeClient(HANDLE(pipe.as_raw_handle()))?;
        let _end = Impersonation;
        OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token)?;
    }
    Ok(Handle(token))
}

#[cfg(test)]
mod tests {
    use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};
    use windows::Win32::{
        Security::{WinAuthenticatedUserSid, WinLocalSystemSid},
        Storage::FileSystem::{SECURITY_ANONYMOUS, SECURITY_CONTEXT_TRACKING, SECURITY_IDENTIFICATION},
    };

    use super::*;

    fn not_impersonating() -> bool {
        let mut token = HANDLE::default();
        // SAFETY: nothing is opened if the thread has no token of its own.
        unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token) }.is_err()
    }

    /// The tests mostly run without admin rights, so another group shows that the question itself works.
    #[tokio::test]
    async fn the_groups_of_the_client_are_asked() {
        let path = format!(r"\\.\pipe\alan-test-client-{}", std::process::id());
        let server = ServerOptions::new().create(&path).unwrap();
        assert!(!is_admin(&server), "nobody is connected");
        let _client = ClientOptions::new().open(&path).unwrap();
        server.connect().await.unwrap();
        assert!(has_group(&server, WinAuthenticatedUserSid).unwrap());
        assert!(!has_group(&server, WinLocalSystemSid).unwrap());
        assert_eq!(is_admin(&server), crate::win::tests_are_elevated());
        assert!(not_impersonating());
    }

    #[tokio::test]
    async fn whoever_hides_is_nobody() {
        for (n, flags) in [
            SECURITY_ANONYMOUS,
            SECURITY_IDENTIFICATION | SECURITY_CONTEXT_TRACKING,
        ]
        .into_iter()
        .enumerate()
        {
            let path = format!(r"\\.\pipe\alan-test-hidden-{n}-{}", std::process::id());
            let server = ServerOptions::new().create(&path).unwrap();
            let _client = ClientOptions::new()
                .security_qos_flags(flags.0)
                .open(&path)
                .unwrap();
            server.connect().await.unwrap();
            assert!(
                !has_group(&server, WinAuthenticatedUserSid).unwrap_or(false),
                "{n}"
            );
            assert!(!is_admin(&server));
            assert!(not_impersonating());
        }
    }
}
