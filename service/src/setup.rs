//! What the installer and the uninstaller do with admin rights, besides copying files.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use windows::Win32::UI::Shell::FOLDERID_ProgramFiles;

use crate::{
    folder,
    roots::{OLD, ROOT, Roots, read_old, read_root},
    run, scm,
    win::known_folder,
};

fn here() -> Result<(PathBuf, PathBuf)> {
    let program = std::env::current_exe()?;
    let folder = program.parent().context("no folder")?.to_owned();
    Ok((program, folder))
}

pub fn install() -> Result<()> {
    let (program, folder) = here()?;
    check_place(&folder, &known_folder(&FOLDERID_ProgramFiles)?)?;
    ensure!(folder.join("wintun.dll").is_file(), "wintun.dll is missing");
    // First, so that a wrong certificate file changes nothing.
    let old = read_old(&folder.join(OLD))?;
    let root = folder.join(ROOT);
    let root = root.is_file().then(|| read_root(&root)).transpose()?;

    folder::prepare(&folder::path()?, &folder::SYSTEM)?;
    if !old.is_empty() || root.is_some() {
        let roots = Roots::of_this_pc()?;
        if let Some((der, fingerprint)) = root {
            ensure!(
                !old.contains(&fingerprint),
                "the certificate is on the list of old ones"
            );
            roots.add(&der)?;
        }
        roots.remove(&old)?;
    }
    scm::install(&program)
}

/// Goes on after an error, so that as little as possible stays.
pub fn uninstall(forget: bool) -> Result<()> {
    let (_, folder) = here()?;
    let state = folder::path()?;
    let results = [
        scm::stop(),
        scm::remove(),
        remove_roots(&folder),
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

fn remove_roots(folder: &Path) -> Result<()> {
    let mut ours = read_old(&folder.join(OLD))?;
    let root = folder.join(ROOT);
    if root.is_file() {
        ours.push(read_root(&root)?.1);
    }
    if !ours.is_empty() {
        Roots::of_this_pc()?.remove(&ours)?;
    }
    Ok(())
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
