//! What comes in from outside through a link, and what goes out to the browser.

const LONGEST_CODE: usize = 200;

/// The invite code of an `alan://join#...` among the program's arguments. Any web page can open such a link, so
/// the code is only shown to the user, who decides.
pub fn invite_in(args: &[String]) -> Option<String> {
    args.iter().find_map(|arg| {
        let rest = arg
            .get(..11)
            .filter(|start| start.eq_ignore_ascii_case("alan://join"))
            .and(arg.get(11..))?;
        let code = rest.strip_prefix('/').unwrap_or(rest).strip_prefix('#')?;
        let fits = !code.is_empty() && code.len() <= LONGEST_CODE;
        (fits && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')).then(|| code.to_owned())
    })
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
    (labels.len() <= 2 && labels.iter().all(good)).then(|| format!("{scheme}://{name}/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invite(arg: &str) -> Option<String> {
        invite_in(&["Alan.exe".into(), arg.into()])
    }

    #[test]
    fn links() {
        assert_eq!(invite("alan://join#AB12C-DE").as_deref(), Some("AB12C-DE"));
        assert_eq!(invite("ALAN://JOIN/#ab").as_deref(), Some("ab"));
        let long = format!("alan://join#{}", "A".repeat(201));
        for bad in [
            "alan://join",
            "alan://join#",
            "alan://leave#AB",
            "alan://join#A B",
            "alan://join#<b>",
            "--x",
            "é",
            &long,
        ] {
            assert_eq!(invite(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_names_under_alan_are_opened() {
        assert_eq!(
            address_of("mygame.alan", true).as_deref(),
            Some("https://mygame.alan/")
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
            "example.com/.alan",
            "user@evil.alan",
            "a:80.alan",
            "a b.alan",
            "x.alan/..",
            "x.alan\n",
            "-a.alan",
            "A.alan",
            "a.b.c.alan",
            "a..alan",
            "file:///c:/x.alan",
        ] {
            assert_eq!(address_of(bad, true), None, "{bad}");
        }
    }
}
