//! Starts this program once more as a process that can use the internet and nearly nothing else.
//!
//! Four walls:
//! - its account: LocalService, without privileges
//! - a list of groups that Windows asks in addition to the account (restricting SIDs). A file that is open to the
//!   account only stays closed, because the account is not on the list
//! - low integrity: nothing of ordinary programs can be written
//! - a job and process policies: no other program, no foreign code, and it ends when we end
//!
//! With fewer groups, or less than low integrity, Windows cannot even start the process. "Authenticated Users"
//! is missing on purpose: with it WMI is open, which can start programs. iroh asks WMI for the default route; without an
//! answer it tells its connections up to five seconds late that the network has changed.

use std::{
    ffi::c_void,
    path::Path,
    ptr::null_mut,
    sync::{Mutex, MutexGuard},
};

use anyhow::{Context, Result, ensure};
use tokio::sync::watch;
use windows::{
    Win32::{
        Foundation::{
            DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, HLOCAL,
            LocalFree, SetHandleInformation, WAIT_OBJECT_0,
        },
        Security::{
            ACL, Authorization::ConvertStringSidToSidW, CreateRestrictedToken, DISABLE_MAX_PRIVILEGE,
            GetSecurityDescriptorDacl, LOGON32_LOGON_SERVICE, LOGON32_PROVIDER_DEFAULT, LogonUserW, PSID,
            SID_AND_ATTRIBUTES, SetTokenInformation, TOKEN_ALL_ACCESS, TOKEN_DEFAULT_DACL,
            TOKEN_MANDATORY_LABEL, TokenDefaultDacl, TokenIntegrityLevel,
        },
        System::{
            Com::CoCreateGuid,
            JobObjects::{
                CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
                JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOB_OBJECT_UILIMIT_DESKTOP, JOB_OBJECT_UILIMIT_DISPLAYSETTINGS,
                JOB_OBJECT_UILIMIT_EXITWINDOWS, JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES,
                JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
                JOB_OBJECT_UILIMIT_WRITECLIPBOARD, JOBOBJECT_BASIC_UI_RESTRICTIONS,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicUIRestrictions,
                JobObjectExtendedLimitInformation, SetInformationJobObject,
            },
            StationsAndDesktops::{
                CloseDesktop, CloseWindowStation, CreateDesktopW, CreateWindowStationW,
                DESKTOP_CONTROL_FLAGS, GetProcessWindowStation, HDESK, HWINSTA, SetProcessWindowStation,
            },
            Threading::{
                CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, DETACHED_PROCESS,
                DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
                GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList,
                LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcessToken, PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST,
                PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, PROCESS_INFORMATION, STARTUPINFOEXW, STARTUPINFOW,
                TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
            },
        },
        UI::Shell::FOLDERID_System,
    },
    core::{HSTRING, PWSTR, w},
};

use crate::win::{Handle, Rights, account_of, known_folder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Account {
    /// For the service. Only SYSTEM can start a process in it.
    LocalService,
    /// The caller's own, with everything taken away that can be: for tests without admin rights.
    #[cfg_attr(not(debug_assertions), expect(dead_code))]
    ThisUser,
}

/// The only groups through which the process gets at anything: Everyone, Users, and Windows' own "restricted".
const GROUPS: [&str; 3] = ["S-1-1-0", "S-1-5-32-545", "S-1-5-12"];
const LOW: &str = "S-1-16-4096";
const ADMINISTRATORS: &str = "S-1-5-32-544";
const SE_GROUP_INTEGRITY: u32 = 0x20;

/// From winbase.h, PROCESS_CREATION_MITIGATION_POLICY_..._ALWAYS_ON: two bits for each.
///
/// Missing: "no system calls for windows" (1 << 28). user32.dll, which we link, does not load with it.
const POLICIES: u64 = 1 // DEP
    | 1 << 8  // every library at a random address
    | 1 << 12 // ends when the heap is damaged
    | 1 << 16 // random addresses from below
    | 1 << 20 // over the whole address space
    | 1 << 24 // ends when a wrong handle is used
    | 1 << 32 // no old ways to add code, such as input methods
    | 1 << 36 // no code made at run time
    | 1 << 44 // libraries of Microsoft only
    | 1 << 48 // no fonts but the system's
    | 1 << 52 // no libraries from the network
    | 1 << 56 // nor from what low integrity can write
    | 1 << 60; // the system's libraries first
const NO_CHILDREN: u32 = 1;

pub struct Sandboxed {
    id: u32,
    process: Handle,
    /// Ends the process when it is closed, also by our own crash.
    _job: Handle,
    _desktop: Option<Desktop>,
    ended: watch::Receiver<Option<u32>>,
}

// SAFETY: handles may be used from every thread.
unsafe impl Send for Sandboxed {}
unsafe impl Sync for Sandboxed {}

impl Sandboxed {
    pub fn id(&self) -> u32 {
        self.id
    }

    /// Returns the exit code, any number of times.
    pub async fn wait(&self) -> u32 {
        let mut ended = self.ended.clone();
        match ended.wait_for(Option::is_some).await {
            Ok(code) => code.unwrap_or(u32::MAX),
            Err(_) => u32::MAX,
        }
    }

    /// Passes a handle on while it runs. Returns the number that it has there; ours is closed.
    pub fn give(&self, handle: Handle) -> Result<usize> {
        let mut there = HANDLE::default();
        // SAFETY: both processes and the handle are open. The new handle belongs to the other process.
        unsafe {
            let us = GetCurrentProcess();
            DuplicateHandle(
                us,
                handle.0,
                self.process.0,
                &mut there,
                0,
                false,
                DUPLICATE_SAME_ACCESS,
            )?;
        }
        Ok(there.0 as usize)
    }

    pub fn kill(&self) {
        // SAFETY: the handle is open. An error means that it has ended.
        let _ = unsafe { TerminateProcess(self.process.0, 1) };
    }
}

impl Drop for Sandboxed {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Starts this program with `args`. It gets the handles in `inherit`, under the same numbers, and no others; ours stay
/// open. They must not be pseudo handles.
pub fn spawn(account: Account, args: &[&str], inherit: &[HANDLE]) -> Result<Sandboxed> {
    let program = std::env::current_exe()?;
    let mut command = command(&program, args)?;
    let (token, owner, group) = token(account)?;
    let desktop = match account {
        Account::LocalService => Some(Desktop::new(&owner, &group)?),
        Account::ThisUser => None,
    };
    let mut place = desktop.as_ref().map(|d| d.path.clone());
    let job = job()?;

    // Programs of the same account could read its memory otherwise.
    let only = match account {
        Account::LocalService => "O:SYD:P(A;;GA;;;SY)".into(),
        Account::ThisUser => format!("D:P(A;;GA;;;SY)(A;;GA;;;{owner})"),
    };
    let rights = Rights::parse(&only)?;
    let attributes = rights.attributes();

    let mut environment = environment()?;
    let system = HSTRING::from(known_folder(&FOLDERID_System)?.as_path());
    let program = HSTRING::from(program.as_path());
    let mut started = PROCESS_INFORMATION::default();
    {
        let jobs = [job.0];
        let mut list = Attributes::new(4)?;
        list.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
        list.set(PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY, &[POLICIES])?;
        list.set(PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, &[NO_CHILDREN])?;
        if !inherit.is_empty() {
            list.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, inherit)?;
        }
        let startup = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: size_of::<STARTUPINFOEXW>() as u32,
                lpDesktop: place.as_mut().map_or(PWSTR::null(), |p| PWSTR(p.as_mut_ptr())),
                ..Default::default()
            },
            lpAttributeList: list.list(),
        };
        let _inheritable = Inheritable::new(inherit)?;
        // SAFETY: everything that is pointed to outlives the call; `command` and `environment` end with zeros.
        unsafe {
            CreateProcessAsUserW(
                Some(token.0),
                &program,
                Some(PWSTR(command.as_mut_ptr())),
                Some(&attributes),
                Some(&attributes),
                !inherit.is_empty(),
                DETACHED_PROCESS | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
                Some(environment.as_mut_ptr().cast::<c_void>()),
                &system,
                (&raw const startup).cast(),
                &mut started,
            )
        }
        .context("cannot start the part for the internet")?;
    }
    let process = Handle(started.hProcess);
    drop(Handle(started.hThread));
    let ended = follow(&process);
    // From here on, `drop` ends it.
    let (sender, receiver) = watch::channel(None);
    let sandboxed = Sandboxed {
        id: started.dwProcessId,
        process,
        _job: job,
        _desktop: desktop,
        ended: receiver,
    };
    let wait = ended?;
    std::thread::Builder::new()
        .name("sandbox".into())
        .spawn(move || sender.send_replace(Some(wait())))?;
    Ok(sandboxed)
}

/// Waits on a handle of its own, so that ours can be closed at any time.
fn follow(process: &Handle) -> Result<impl FnOnce() -> u32 + Send + 'static> {
    struct Shared(Handle);
    // SAFETY: handles may be used from every thread.
    unsafe impl Send for Shared {}
    let mut copy = HANDLE::default();
    // SAFETY: an open handle, and room for the new one, which `Handle` closes.
    let copy = unsafe {
        let us = GetCurrentProcess();
        DuplicateHandle(us, process.0, us, &mut copy, 0, false, DUPLICATE_SAME_ACCESS)?;
        Shared(Handle(copy))
    };
    Ok(move || {
        let copy = copy;
        let mut code = u32::MAX;
        // SAFETY: open until the end of this.
        unsafe {
            if WaitForSingleObject(copy.0.0, INFINITE) == WAIT_OBJECT_0 {
                let _ = GetExitCodeProcess(copy.0.0, &mut code);
            }
        }
        code
    })
}

/// What Windows needs to start it, the account that it belongs to, and the group that only it has.
fn token(account: Account) -> Result<(Handle, String, String)> {
    let mut full = HANDLE::default();
    // SAFETY: room for the token, which `Handle` closes. LocalService has no password.
    let full = unsafe {
        match account {
            Account::LocalService => LogonUserW(
                w!("LocalService"),
                w!("NT AUTHORITY"),
                None,
                LOGON32_LOGON_SERVICE,
                LOGON32_PROVIDER_DEFAULT,
                &mut full,
            )
            .context("cannot use the account LocalService")?,
            Account::ThisUser => OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut full)?,
        }
        Handle(full)
    };
    let owner = account_of(full.0)?;

    // A group that nobody else has: what the process makes for itself, it can open again.
    let own = own_group()?;
    let groups = GROUPS.iter().copied().chain([own.as_str()]);
    let groups = groups.map(Sid::parse).collect::<Result<Vec<_>>>()?;
    let groups: Vec<_> = groups.iter().map(|sid| sid.with(0)).collect();
    let administrators = Sid::parse(ADMINISTRATORS)?;
    let mut token = HANDLE::default();
    // SAFETY: the groups outlive the call, and `Handle` closes the new token.
    let token = unsafe {
        CreateRestrictedToken(
            full.0,
            DISABLE_MAX_PRIVILEGE,
            Some(&[administrators.with(0)]),
            None,
            Some(&groups),
            &mut token,
        )?;
        Handle(token)
    };

    let access = Rights::parse(&format!("D:(A;;GA;;;SY)(A;;GA;;;{owner})(A;;GA;;;{own})"))?;
    let (mut present, mut defaulted) = (false.into(), false.into());
    let mut list: *mut ACL = null_mut();
    let low = Sid::parse(LOW)?;
    let label = TOKEN_MANDATORY_LABEL {
        Label: low.with(SE_GROUP_INTEGRITY),
    };
    // SAFETY: `list` points into `access`, and both outlive the calls, as `low` does.
    unsafe {
        GetSecurityDescriptorDacl(access.descriptor(), &mut present, &mut list, &mut defaulted)?;
        let default = TOKEN_DEFAULT_DACL { DefaultDacl: list };
        SetTokenInformation(
            token.0,
            TokenDefaultDacl,
            (&raw const default).cast(),
            size_of_val(&default) as u32,
        )?;
        SetTokenInformation(
            token.0,
            TokenIntegrityLevel,
            (&raw const label).cast(),
            size_of_val(&label) as u32,
        )?;
    }
    Ok((token, owner, own))
}

/// An empty desktop. The libraries for windows do not load without one, and the service's own is closed to the process.
struct Desktop {
    station: HWINSTA,
    desktop: HDESK,
    path: Vec<u16>,
}

impl Desktop {
    fn new(owner: &str, group: &str) -> Result<Self> {
        const ALL: u32 = 0x1000_0000;
        let name = format!("Alan-{}", crate::folder::random()?);
        let rights = format!("D:P(A;;GA;;;SY)(A;;GA;;;{owner})(A;;GA;;;{group})S:(ML;;NW;;;LW)");
        let rights = Rights::parse(&rights)?;
        let attributes = rights.attributes();
        // SAFETY: names and attributes outlive the calls. `made` closes what was opened, also after an error. The
        // service has no windows, so nothing notices that its station changes for a moment.
        unsafe {
            let station = CreateWindowStationW(&HSTRING::from(&name), 0, ALL, Some(&attributes))
                .context("cannot make a window station")?;
            let path = format!("{name}\\Default\0").encode_utf16().collect();
            let mut made = Desktop {
                station,
                desktop: HDESK::default(),
                path,
            };
            let ours = GetProcessWindowStation()?;
            SetProcessWindowStation(station)?;
            let desktop = CreateDesktopW(
                w!("Default"),
                None,
                None,
                DESKTOP_CONTROL_FLAGS(0),
                ALL,
                Some(&attributes),
            );
            SetProcessWindowStation(ours)?;
            made.desktop = desktop.context("cannot make a desktop")?;
            Ok(made)
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        // SAFETY: ours, and no thread of this process uses them.
        unsafe {
            if !self.desktop.is_invalid() {
                let _ = CloseDesktop(self.desktop);
            }
            let _ = CloseWindowStation(self.station);
        }
    }
}

fn own_group() -> Result<String> {
    // SAFETY: no arguments.
    let random = unsafe { CoCreateGuid()? }.to_u128();
    let part = |n: u32| (random >> (32 * n)) as u32;
    Ok(format!("S-1-9-{}-{}-{}-{}", part(0), part(1), part(2), part(3)))
}

fn job() -> Result<Handle> {
    // SAFETY: no arguments; closed by `Handle`.
    let job = Handle(unsafe { CreateJobObjectW(None, None)? });
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
        | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    let windows = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
            | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
            | JOB_OBJECT_UILIMIT_EXITWINDOWS
            | JOB_OBJECT_UILIMIT_GLOBALATOMS
            | JOB_OBJECT_UILIMIT_HANDLES
            | JOB_OBJECT_UILIMIT_READCLIPBOARD
            | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
            | JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
    };
    // SAFETY: both structures have the size that is given.
    unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )?;
        SetInformationJobObject(
            job.0,
            JobObjectBasicUIRestrictions,
            (&raw const windows).cast(),
            size_of_val(&windows) as u32,
        )?;
    }
    Ok(job)
}

/// In quotes, and only what needs no escapes inside them.
fn command(program: &Path, args: &[&str]) -> Result<Vec<u16>> {
    let program = program.to_str().context("the path is no text")?;
    let mut command = format!("\"{program}\"");
    for arg in args {
        ensure!(
            !arg.contains(['"', '\0']) && !arg.ends_with('\\'),
            "this argument cannot be passed on"
        );
        command.push_str(&format!(" \"{arg}\""));
    }
    Ok(command.encode_utf16().chain([0]).collect())
}

/// Nothing of ours but what Windows' own libraries need.
fn environment() -> Result<Vec<u16>> {
    let system = known_folder(&FOLDERID_System)?;
    let windows = system.parent().context("no folder of Windows")?;
    let (system, windows) = (system.display(), windows.display());
    let drive: String = windows.to_string().chars().take(2).collect();
    let mut all = vec![
        format!("PATH={system}"),
        format!("SystemDrive={drive}"),
        format!("SystemRoot={windows}"),
        format!("windir={windows}"),
    ];
    if let Ok(name) = std::env::var("COMPUTERNAME") {
        all.insert(0, format!("COMPUTERNAME={name}"));
    }
    let lines = all.iter().flat_map(|line| line.encode_utf16().chain([0]));
    Ok(lines.chain([0]).collect())
}

/// Handles that a new process may inherit for as long as this lives. One at a time: another process that starts
/// meanwhile with an inheritance of its own could get them too.
struct Inheritable<'a> {
    handles: &'a [HANDLE],
    _alone: MutexGuard<'static, ()>,
}

impl<'a> Inheritable<'a> {
    fn new(handles: &'a [HANDLE]) -> Result<Self> {
        static ONE: Mutex<()> = Mutex::new(());
        let all = Inheritable {
            handles,
            _alone: ONE.lock().unwrap_or_else(|e| e.into_inner()),
        };
        for handle in handles {
            // SAFETY: the caller's handles are open.
            unsafe { SetHandleInformation(*handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT) }?;
        }
        Ok(all)
    }
}

impl Drop for Inheritable<'_> {
    fn drop(&mut self) {
        for handle in self.handles {
            // SAFETY: as above.
            let _ = unsafe { SetHandleInformation(*handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)) };
        }
    }
}

struct Sid(PSID);

impl Sid {
    fn parse(text: &str) -> Result<Self> {
        let mut sid = PSID::default();
        // SAFETY: Windows allocates it, and `drop` frees it.
        unsafe { ConvertStringSidToSidW(&HSTRING::from(text), &mut sid)? };
        Ok(Sid(sid))
    }

    /// Valid as long as `self`.
    fn with(&self, attributes: u32) -> SID_AND_ATTRIBUTES {
        SID_AND_ATTRIBUTES {
            Sid: self.0,
            Attributes: attributes,
        }
    }
}

impl Drop for Sid {
    fn drop(&mut self) {
        // SAFETY: allocated by Windows for us.
        unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}

/// What is said about a process when it is created. The values are pointed to, not copied.
struct Attributes<'a> {
    memory: Vec<usize>,
    values: std::marker::PhantomData<&'a ()>,
}

impl<'a> Attributes<'a> {
    fn new(count: u32) -> Result<Self> {
        let mut size = 0;
        // SAFETY: the first call only asks for the size, the second gets that much.
        unsafe {
            let _ = InitializeProcThreadAttributeList(None, count, None, &mut size);
            let mut memory = vec![0usize; size.div_ceil(size_of::<usize>())];
            let list = LPPROC_THREAD_ATTRIBUTE_LIST(memory.as_mut_ptr().cast());
            InitializeProcThreadAttributeList(Some(list), count, None, &mut size)?;
            Ok(Attributes {
                memory,
                values: std::marker::PhantomData,
            })
        }
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        LPPROC_THREAD_ATTRIBUTE_LIST(self.memory.as_mut_ptr().cast())
    }

    fn set<T>(&mut self, what: u32, value: &'a [T]) -> Result<()> {
        // SAFETY: the values live as long as this.
        unsafe {
            UpdateProcThreadAttribute(
                self.list(),
                0,
                what as usize,
                Some(value.as_ptr().cast()),
                size_of_val(value),
                None,
                None,
            )
        }
        .with_context(|| format!("attribute {what:#x} of the new process"))
    }
}

impl Drop for Attributes<'_> {
    fn drop(&mut self) {
        // SAFETY: made by `new`.
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_stay_apart() {
        let made = command(Path::new(r"C:\Program Files\a.exe"), &["network", r"C:\a b"]).unwrap();
        let text = String::from_utf16(&made).unwrap();
        assert_eq!(text, "\"C:\\Program Files\\a.exe\" \"network\" \"C:\\a b\"\0");
        for wrong in ["a\" b", "a\\", "a\0b"] {
            assert!(command(Path::new("a.exe"), &[wrong]).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn our_environment_is_not_passed_on() {
        let text = String::from_utf16(&environment().unwrap()).unwrap();
        assert!(
            text.ends_with("\0\0") && text.contains("\0SystemRoot="),
            "{text:?}"
        );
        assert!(
            !text.contains("USERPROFILE") && !text.contains("CARGO"),
            "{text:?}"
        );
    }
}
