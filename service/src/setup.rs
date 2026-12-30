//! What the installer and the uninstaller do with admin rights, besides copying files.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use windows::Win32::{
    Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash},
    UI::Shell::FOLDERID_ProgramFiles,
};

use crate::{
    authority::{self, OwnAuthority},
    folder,
    roots::Roots,
    run, scm,
    win::known_folder,
};

/// Of versions before 0.5, which came with a certificate of the owner's. `install` takes back the trust in it.
const OLD: [&str; 2] = ["root.crt", "old-roots.txt"];

/// `sums`: `name=SHA-256` of every file that the installer brings. When files are replaced, one that is in use is
/// skipped without a word, and the old one would go on running. An old version of this program fails here too.
pub fn check(sums: &[&str]) -> Result<()> {
    compare(&here()?.1, sums)
}

fn compare(folder: &Path, sums: &[&str]) -> Result<()> {
    ensure!(!sums.is_empty(), "no files to check");
    let sums = sums
        .iter()
        .map(|sum| sum.split_once('=').context("name=sum is needed"));
    let sums = sums.collect::<Result<Vec<_>>>()?;
    for (name, sum) in &sums {
        let path = folder.join(name);
        let found = std::fs::read(&path).with_context(|| format!("cannot read {}", path.display()))?;
        ensure!(
            sha256(&found)?.eq_ignore_ascii_case(sum),
            "{} was not replaced, because another program uses it",
            path.display()
        );
    }
    Ok(())
}

fn sha256(bytes: &[u8]) -> Result<String> {
    let mut sum = [0; 32];
    // SAFETY: a constant for the algorithm, and room for its result.
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut sum) }.ok()?;
    Ok(data_encoding::HEXLOWER.encode(&sum))
}

fn here() -> Result<(PathBuf, PathBuf)> {
    let program = std::env::current_exe()?;
    let folder = program.parent().context("no folder")?.to_owned();
    Ok((program, folder))
}

pub fn install() -> Result<()> {
    let (program, folder) = here()?;
    check_place(&folder, &known_folder(&FOLDERID_ProgramFiles)?)?;
    ensure!(folder.join("wintun.dll").is_file(), "wintun.dll is missing");
    let state = folder::path()?;
    folder::prepare(&state, &folder::SYSTEM)?;
    OwnAuthority::open(&state)?.trust(&Roots::of_this_pc()?)?;
    for old in OLD {
        // They do nothing any more, so one that stays is no harm.
        let _ = std::fs::remove_file(folder.join(old));
    }
    scm::install(&program)
}

/// Goes on after an error, so that as little as possible stays.
pub fn uninstall(forget: bool) -> Result<()> {
    let state = folder::path()?;
    let is_safe = folder::is_safe(&state, &folder::SYSTEM);
    let results = [
        scm::stop(),
        scm::remove(),
        Roots::of_this_pc().and_then(|roots| authority::remove(&state, is_safe, &roots)),
        if forget {
            folder::delete(&state, &folder::SYSTEM)
        } else {
            Ok(())
        },
    ];
    run::clean();
    let errors: Vec<String> = results
        .into_iter()
        .filter_map(Result::err)
        .map(|e| format!("{e:#}"))
        .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        bail!(errors.join("\n"))
    }
}

/// The service runs as SYSTEM: where users can write, they could put another program in its place.
fn check_place(folder: &Path, programs: &Path) -> Result<()> {
    let (folder, programs) = (folder.canonicalize()?, programs.canonicalize()?);
    ensure!(
        folder.starts_with(&programs) && folder != programs,
        "Alan must be installed in {}",
        programs.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_file_that_stayed_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let (app, service) = (
            format!("Alan.exe={abc}"),
            format!("alan-service.exe={}", abc.to_uppercase()),
        );
        let sums = [app.as_str(), service.as_str()];
        std::fs::write(dir.path().join("Alan.exe"), "abc").unwrap();
        assert!(compare(dir.path(), &sums).is_err());
        std::fs::write(dir.path().join("alan-service.exe"), "old").unwrap();
        let error = compare(dir.path(), &sums).unwrap_err().to_string();
        assert!(error.contains("alan-service.exe was not replaced"), "{error}");
        std::fs::write(dir.path().join("alan-service.exe"), "abc").unwrap();
        compare(dir.path(), &sums).unwrap();
        assert!(compare(dir.path(), &[]).is_err());
    }

    #[test]
    fn only_program_files_is_a_safe_place() {
        let dir = tempfile::tempdir().unwrap();
        let programs = dir.path().join("Program Files");
        for folder in ["Program Files/Alan", "Program Files (x86)", "Games/Alan"] {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        check_place(&programs.join("Alan"), &programs).unwrap();
        for wrong in [
            "Program Files",
            "Program Files (x86)",
            "Games/Alan",
            "Program Files/../Games/Alan",
        ] {
            assert!(
                check_place(&dir.path().join(wrong), &programs).is_err(),
                "{wrong}"
            );
        }
    }
}
