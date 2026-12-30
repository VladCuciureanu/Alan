//! What comes in from outside through a link or a file, and what goes out to the browser or into a file.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf, Prefix};

/// Of a code, a link or a file.
const LONGEST: usize = 4096;
/// Of files that hold a link.
const ENDING: &str = "alan";

/// Something that Alan was opened with. Any web page can open a link, and anybody can send a file, so the text is only
/// shown to the user, who decides.
#[derive(Debug, PartialEq)]
pub enum Given {
    Link(String),
    File(String),
    /// A file with the right ending that holds no text of ours, is too large or cannot be read.
    BadFile,
}

/// The first `alan://join#...` or `.alan` file among the program's arguments.
pub fn given_in(args: &[String]) -> Option<Given> {
    args.iter()
        .skip(1)
        .find_map(|arg| code_in(arg).map(Given::Link).or_else(|| file_in(arg)))
}

fn code_in(arg: &str) -> Option<String> {
    let rest = arg
        .get(..11)
        .filter(|start| start.eq_ignore_ascii_case("alan://join"))
        .and(arg.get(11..))?;
    let code = rest.strip_prefix('/').unwrap_or(rest).strip_prefix('#')?;
    let fits = !code.is_empty() && code.len() <= LONGEST;
    (fits && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).then(|| code.to_owned())
}

fn file_in(arg: &str) -> Option<Given> {
    let path = Path::new(arg);
    let ours = path
        .extension()
        .is_some_and(|end| end.eq_ignore_ascii_case(ENDING));
    if !ours || !path.is_absolute() {
        return None;
    }
    Some(read(path).map_or(Given::BadFile, Given::File))
}

fn read(path: &Path) -> Option<String> {
    // A path to another PC would tell it who asks, and one to a device is no file
    if !is_on_a_disk(path) || !path.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    let most = LONGEST as u64 + 1;
    File::open(path).ok()?.take(most).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    (text.len() <= LONGEST).then_some(text)
}

fn is_on_a_disk(path: &Path) -> bool {
    match path.components().next() {
        Some(Component::Prefix(prefix)) => matches!(prefix.kind(), Prefix::Disk(_)),
        _ => !cfg!(windows),
    }
}

/// Puts a link into a new `.alan` file in this folder, and answers with the file's name. Nothing but a link is written.
pub fn save(folder: &Path, name: &str, link: &str) -> io::Result<String> {
    if !is_link(link) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a link"));
    }
    let name = file_name(name);
    for n in 1..100 {
        let name = match n {
            1 => format!("{name}.{ENDING}"),
            _ => format!("{name} ({n}).{ENDING}"),
        };
        let path: PathBuf = folder.join(&name);
        match File::create_new(path) {
            Ok(mut file) => {
                file.write_all(link.as_bytes())?;
                return Ok(name);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// `https://<address>/i#<code>`
fn is_link(text: &str) -> bool {
    let Some((address, code)) = text
        .strip_prefix("https://")
        .and_then(|rest| rest.split_once("/i#"))
    else {
        return false;
    };
    let of = |text: &str, more: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || more.contains(c))
    };
    text.len() <= LONGEST && of(address, ".-:") && of(code, "-")
}

/// What a file may be called on every system.
fn file_name(name: &str) -> String {
    let kept: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || " -_()".contains(*c))
        .take(60)
        .collect();
    let kept = kept.trim();
    // `CON`, `COM1` and the like are devices, whatever their ending
    let device = kept.len() <= 4 && {
        let upper = kept.to_uppercase();
        ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str())
            || upper.starts_with("COM")
            || upper.starts_with("LPT")
    };
    if kept.is_empty() || device {
        return format!("Alan {kept}").trim().to_owned();
    }
    kept.to_owned()
}

/// The address of a name under `.alan`, or nothing for any other.
pub fn address_of(name: &str, https: bool) -> Option<String> {
    let labels: Vec<&str> = name.strip_suffix(".alan")?.split('.').collect();
    let good = |label: &&str| {
        (1..=32).contains(&label.len())
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    };
    let scheme = if https { "https" } else { "http" };
    (labels.len() == 2 && labels.iter().all(good)).then(|| format!("{scheme}://{name}/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: &str = "https://desk.example.com/i#0C0AB-12";

    fn given(arg: &str) -> Option<Given> {
        given_in(&["Alan.exe".into(), arg.into()])
    }

    #[test]
    fn links() {
        assert_eq!(
            given("alan://join#AB12C-DE"),
            Some(Given::Link("AB12C-DE".into()))
        );
        assert_eq!(given("ALAN://JOIN/#ab"), Some(Given::Link("ab".into())));
        // As long as a pass with the longest name and address
        let long = "A".repeat(900);
        assert_eq!(
            given(&format!("alan://join#{long}")),
            Some(Given::Link(long.clone()))
        );
        let long = format!("alan://join#{}", "A".repeat(LONGEST + 1));
        for bad in [
            "alan://join",
            "alan://join#",
            "alan://leave#AB",
            "alan://join#A B",
            "alan://join#<b>",
            "alan://join/x.alan",
            "--x",
            "é",
            &long,
        ] {
            assert_eq!(given(bad), None, "{bad}");
        }
    }

    #[test]
    fn files() {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = folder.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path.to_str().unwrap().to_owned()
        };
        assert_eq!(
            given(&file("pass.alan", LINK.as_bytes())),
            Some(Given::File(LINK.into()))
        );
        assert_eq!(given(&file("PASS 2.ALAN", b"x")), Some(Given::File("x".into())));
        assert_eq!(
            given(&file("full.alan", &[b'A'; LONGEST])),
            Some(Given::File("A".repeat(LONGEST)))
        );
        for (name, bytes) in [
            ("large.alan", &[b'A'; LONGEST + 1][..]),
            ("picture.alan", b"\x89PNG\xff"),
        ] {
            assert_eq!(given(&file(name, bytes)), Some(Given::BadFile), "{name}");
        }
        assert_eq!(given(&file("pass.txt", LINK.as_bytes())), None);
        assert_eq!(given(&file("alan", LINK.as_bytes())), None);

        std::fs::create_dir(folder.path().join("folder.alan")).unwrap();
        for bad in ["folder.alan", "nothing.alan"] {
            let path = folder.path().join(bad);
            assert_eq!(given(path.to_str().unwrap()), Some(Given::BadFile), "{bad}");
        }
        // Only what the system opens us with, which is the whole path
        assert_eq!(given("pass.alan"), None);
    }

    #[cfg(windows)]
    #[test]
    fn no_other_pc_and_no_device_is_asked() {
        for path in [
            r"\\127.0.0.1\share\pass.alan",
            r"\\.\pipe\pass.alan",
            r"\\?\C:\pass.alan",
        ] {
            assert!(!is_on_a_disk(Path::new(path)), "{path}");
            assert_eq!(given(path), Some(Given::BadFile), "{path}");
        }
    }

    #[test]
    fn a_link_is_saved_as_a_new_file() {
        let folder = tempfile::tempdir().unwrap();
        let save = |name: &str, link: &str| save(folder.path(), name, link);
        assert_eq!(save("Vlad’s front desk", LINK).unwrap(), "Vlads front desk.alan");
        assert_eq!(
            save("Vlad’s front desk", LINK).unwrap(),
            "Vlads front desk (2).alan"
        );
        assert_eq!(save(r"..\..\evil.exe", LINK).unwrap(), "evilexe.alan");
        assert_eq!(save("con", LINK).unwrap(), "Alan con.alan");
        assert_eq!(save("\u{202e}/:", LINK).unwrap(), "Alan.alan");
        let path = folder.path().join("Vlads front desk (2).alan");
        assert_eq!(given(path.to_str().unwrap()), Some(Given::File(LINK.into())));

        for bad in [
            "",
            "calc.exe",
            "http://desk.example.com/i#AB",
            "https://desk.example.com/i#",
            "https:///i#AB",
            "https://desk.example.com/i#AB\r\ncalc",
            "https://a b/i#AB",
        ] {
            assert!(save("x", bad).is_err(), "{bad}");
        }
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 5);
    }

    #[test]
    fn only_names_under_alan_are_opened() {
        assert_eq!(
            address_of("my-game.treehouse.alan", true).as_deref(),
            Some("https://my-game.treehouse.alan/")
        );
        assert_eq!(
            address_of("minecraft.treehouse.alan", false).as_deref(),
            Some("http://minecraft.treehouse.alan/")
        );
        for bad in [
            "alan",
            ".alan",
            "example.com",
            "alan.example.com",
            "my-game.alan",
            "example.com/.treehouse.alan",
            "user@evil.b.alan",
            "a:80.b.alan",
            "a b.c.alan",
            "x.b.alan/..",
            "x.b.alan\n",
            "-a.b.alan",
            "A.b.alan",
            "a.b.c.alan",
            "a..alan",
            "file:///c:/x.alan",
        ] {
            assert_eq!(address_of(bad, true), None, "{bad}");
        }
    }
}
