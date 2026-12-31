//! The folder in ProgramData. Every user may create folders there, so one that is already present may be planted: made
//! by somebody without rights, who then controls what is in it, or a link to another place.

use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, HLOCAL, LocalFree},
        Security::{
            Authorization::{
                ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
                SE_FILE_OBJECT,
            },
            DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        },
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, CreateFileW, FILE_ATTRIBUTE_DIRECTORY,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
            GetFileInformationByHandle, OPEN_EXISTING, READ_CONTROL,
        },
        System::Com::CoCreateGuid,
        UI::Shell::FOLDERID_ProgramData,
    },
    core::{HRESULT, PCWSTR, PWSTR},
};

use crate::win::{Handle, Rights, known_folder, take_text};

/// Who may own the folder and have access to it, in SDDL. The first becomes the owner.
pub struct Trusted<'a>(pub &'a [&'a str]);

/// Administrators and SYSTEM.
pub const SYSTEM: Trusted = Trusted(&["BA", "SY"]);

#[derive(Debug, PartialEq, Eq)]
enum Found {
    Nothing,
    Ours,
    /// Made by somebody else, or no folder at all.
    Planted,
    /// Made by one of us, but others got access.
    Opened(String),
}

pub fn path() -> Result<PathBuf> {
    Ok(known_folder(&FOLDERID_ProgramData)?.join("Alan"))
}

/// Returns only when `path` is a folder that nobody else could ever write to. A planted one is moved aside, unread.
pub fn prepare(path: &Path, trusted: &Trusted) -> Result<()> {
    match look_at(path, trusted)? {
        Found::Ours => return Ok(()),
        Found::Nothing => {}
        Found::Planted => {
            // A name that nobody can occupy in advance.
            let aside = path.with_extension(format!("not-ours-{}", random()?));
            // Moves a link itself, not what it points to.
            std::fs::rename(path, &aside).with_context(|| {
                format!(
                    "Another program made the folder {} and holds it open. Restart Windows, delete or rename that \
                     folder, and try again",
                    path.display()
                )
            })?;
        }
        // Moving this one aside would silently replace the user's identity.
        Found::Opened(rights) => bail!(
            "other users got access to {} ({rights}): it is not used",
            path.display()
        ),
    }
    let rights = Rights::parse(&sddl(trusted))?;
    // SAFETY: both arguments outlive the call. With the rights in the same step, there is no moment without them.
    unsafe { CreateDirectoryW(PCWSTR(wide(path).as_ptr()), Some(&rights.attributes())) }
        .with_context(|| format!("cannot create {}", path.display()))?;
    ensure!(
        look_at(path, trusted)? == Found::Ours,
        "{} did not get its access rights",
        path.display()
    );
    Ok(())
}

/// Whether nobody else can write to it. False if there is none.
pub fn is_safe(path: &Path, trusted: &Trusted) -> bool {
    look_at(path, trusted).is_ok_and(|found| found == Found::Ours)
}

/// Deletes the folder if it is ours.
pub fn delete(path: &Path, trusted: &Trusted) -> Result<()> {
    match look_at(path, trusted)? {
        // Does not follow links.
        Found::Ours | Found::Opened(_) => {
            std::fs::remove_dir_all(path).with_context(|| format!("cannot delete {}", path.display()))
        }
        Found::Nothing | Found::Planted => Ok(()),
    }
}

pub fn random() -> Result<String> {
    // SAFETY: no arguments.
    Ok(format!("{:?}", unsafe { CoCreateGuid()? }).to_lowercase())
}

fn sddl(Trusted(accounts): &Trusted) -> String {
    let access: String = accounts.iter().map(|a| format!("(A;OICI;FA;;;{a})")).collect();
    format!("O:{}D:P{access}", accounts[0])
}

fn look_at(path: &Path, trusted: &Trusted) -> Result<Found> {
    let missing = [ERROR_FILE_NOT_FOUND.to_hresult(), HRESULT::from_win32(3)];
    // SAFETY: the path outlives the call; the handle is closed by `Handle`. A link is opened itself, not followed.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide(path).as_ptr()),
            (READ_CONTROL | FILE_READ_ATTRIBUTES).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    };
    let handle = match handle {
        Ok(handle) => Handle(handle),
        Err(e) if missing.contains(&e.code()) => return Ok(Found::Nothing),
        Err(e) => return Err(e).with_context(|| format!("cannot look at {}", path.display())),
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: an open handle and room for the answer.
    unsafe { GetFileInformationByHandle(handle.0, &mut info)? };
    let is = |flag: u32| info.dwFileAttributes & flag != 0;
    if !is(FILE_ATTRIBUTE_DIRECTORY.0) || is(FILE_ATTRIBUTE_REPARSE_POINT.0) {
        return Ok(Found::Planted);
    }
    judge(&rights_of(&handle)?, trusted)
}

fn rights_of(handle: &Handle) -> Result<String> {
    let what = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    let mut text = PWSTR::null();
    // SAFETY: Windows allocates both, and both are freed here.
    unsafe {
        GetSecurityInfo(
            handle.0,
            SE_FILE_OBJECT,
            what,
            None,
            None,
            None,
            None,
            Some(&mut descriptor),
        )
        .ok()?;
        let result = ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            what,
            &mut text,
            None,
        );
        LocalFree(Some(HLOCAL(descriptor.0)));
        result?;
        take_text(text)
    }
}

/// `rights` is SDDL such as `O:BAD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)`.
fn judge(rights: &str, Trusted(accounts): &Trusted) -> Result<Found> {
    let (owner, access) = rights
        .strip_prefix("O:")
        .and_then(|r| r.split_once("D:"))
        .with_context(|| format!("unexpected access rights {rights}"))?;
    if !accounts.contains(&owner) {
        return Ok(Found::Planted);
    }
    let mut parts = access.split('(');
    // P: nothing is inherited from ProgramData, where everybody may add files.
    let closed = parts.next().is_some_and(|flags| flags.contains('P'));
    let mut entries = parts.peekable();
    let only_ours = entries.peek().is_some()
        && entries.all(|entry| {
            let fields: Vec<&str> = entry.trim_end_matches(')').split(';').collect();
            fields.len() == 6 && accounts.contains(&fields[5])
        });
    Ok(if closed && only_ours {
        Found::Ours
    } else {
        Found::Opened(rights.into())
    })
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// As Windows writes this account in access rights.
    fn this_user() -> String {
        let me = crate::win::this_user().unwrap();
        match me.starts_with("S-1-5-21-") && me.ends_with("-500") {
            true => "LA".into(),
            false => me,
        }
    }

    #[test]
    fn a_new_folder_is_closed_from_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let me = this_user();
        let trusted = [me.as_str()];
        let trusted = Trusted(&trusted);
        let path = dir.path().join("Alan");
        prepare(&path, &trusted).unwrap();
        assert_eq!(look_at(&path, &trusted).unwrap(), Found::Ours);
        prepare(&path, &trusted).unwrap(); // the next start
        fs::write(path.join("a"), "a").unwrap();
        fs::create_dir(path.join("sub")).unwrap();
        // What is created inside inherits only that.
        for inside in ["a", "sub"] {
            let icacls = std::process::Command::new("icacls")
                .arg(path.join(inside))
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&icacls.stdout).into_owned();
            assert_eq!(text.matches("(F)").count(), 1, "{text}");
            assert!(!text.contains("Users:"), "{text}");
        }
        delete(&path, &trusted).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn a_planted_folder_or_link_is_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let me = this_user();
        // For this test, whoever runs it is the stranger: only SYSTEM is trusted as an owner.
        let path = dir.path().join("Alan");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("device.key"), "planted").unwrap();
        let system = Trusted(&["SY"]);
        assert_eq!(look_at(&path, &system).unwrap(), Found::Planted);
        delete(&path, &system).unwrap();
        assert!(path.exists(), "what is not ours is not deleted");

        // A junction needs no rights. Its target must stay untouched.
        let target = dir.path().join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("important"), "x").unwrap();
        let link = dir.path().join("Link");
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&link, &target])
            .output()
            .unwrap();
        assert!(made.status.success());
        let trusted = [me.as_str()];
        let trusted = Trusted(&trusted);
        assert_eq!(look_at(&link, &trusted).unwrap(), Found::Planted);
        prepare(&link, &trusted).unwrap();
        assert_eq!(look_at(&link, &trusted).unwrap(), Found::Ours);
        assert_eq!(fs::read_dir(&link).unwrap().count(), 0);
        assert!(target.join("important").exists());
        let aside = |name: &str| {
            let entries = fs::read_dir(dir.path()).unwrap();
            let names = entries.map(|e| e.unwrap().file_name().into_string().unwrap());
            names
                .filter(|n| n.starts_with(&format!("{name}.not-ours-")))
                .count()
        };
        assert_eq!(aside("Link"), 1);

        // A file in the way.
        let file = dir.path().join("File");
        fs::write(&file, "x").unwrap();
        prepare(&file, &trusted).unwrap();
        assert!(file.is_dir());
    }

    #[test]
    fn many_planted_folders_do_not_get_in_the_way() {
        let dir = tempfile::tempdir().unwrap();
        let me = this_user();
        let trusted = [me.as_str()];
        let trusted = Trusted(&trusted);
        let path = dir.path().join("Alan");
        for n in 1..150 {
            fs::create_dir(dir.path().join(format!("Alan.not-ours-{n}"))).unwrap();
        }
        fs::write(&path, "x").unwrap();
        prepare(&path, &trusted).unwrap();
        assert_eq!(look_at(&path, &trusted).unwrap(), Found::Ours);
    }

    #[test]
    fn a_planted_folder_that_is_held_open_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Alan");
        fs::create_dir(&path).unwrap();
        let _held = fs::File::create(path.join("held")).unwrap();
        let error = prepare(&path, &SYSTEM).unwrap_err().to_string();
        assert!(error.contains(path.to_str().unwrap()), "{error}");
        assert!(path.join("held").exists());
    }

    #[test]
    fn a_folder_that_was_opened_to_others_is_refused_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let me = this_user();
        // With admin rights, new folders belong to the administrators.
        let trusted = [me.as_str(), "BA"];
        let trusted = Trusted(&trusted);
        let path = dir.path().join("Alan");
        fs::create_dir(&path).unwrap(); // inherits the rights of the folder above
        fs::write(path.join("device.key"), "x").unwrap();
        assert!(prepare(&path, &trusted).is_err());
        assert!(path.join("device.key").exists());
    }

    #[test]
    fn rights_are_judged() {
        let judge = |rights: &str| judge(rights, &SYSTEM).unwrap();
        assert_eq!(judge(&sddl(&SYSTEM)), Found::Ours);
        assert_eq!(judge("O:SYD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"), Found::Ours);
        assert_eq!(judge("O:S-1-5-21-1D:P(A;OICI;FA;;;SY)"), Found::Planted);
        for opened in [
            "O:BAD:(A;OICI;FA;;;SY)",
            "O:BAD:AI(A;OICIID;FA;;;SY)",
            "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FR;;;BU)",
            "O:BAD:P(A;;FA;;;S-1-5-21-1)",
            "O:BAD:P",
            "O:BAD:NO_ACCESS_CONTROL",
        ] {
            assert!(matches!(judge(opened), Found::Opened(_)), "{opened}");
        }
    }
}
