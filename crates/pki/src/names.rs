use anyhow::{Result, ensure};

/// Accepts exactly what Alan's name server answers for: `<entry>.<room>.alan`.
/// No wildcards: the few names of a site are listed one by one. A part is at most as long as DNS allows, because a number may
/// follow the 32 letters of a room.
pub fn check(name: &str) -> Result<()> {
    let Some(labels) = name.strip_suffix(".alan") else {
        anyhow::bail!("{name:?} does not end in .alan");
    };
    let labels: Vec<&str> = labels.split('.').collect();
    ensure!(
        labels.len() == 2,
        "{name:?} needs two parts before .alan: a name and its room"
    );
    for label in labels {
        ensure!(
            (1..=63).contains(&label.len())
                && label
                    .bytes()
                    .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
                && !label.starts_with('-')
                && !label.ends_with('-'),
            "{name:?}: each part needs 1 to 63 of a-z, 0-9 and -, with no - at its start or end"
        );
        // "xn--" marks an encoded international name, which a browser may show as look-alike letters.
        ensure!(
            label.get(2..4) != Some("--"),
            "{name:?}: international names (xn--) are not issued"
        );
    }
    Ok(())
}

pub fn check_all(names: &[String]) -> Result<()> {
    ensure!(!names.is_empty(), "no name given");
    for (i, name) in names.iter().enumerate() {
        check(name)?;
        ensure!(!names[..i].contains(name), "{name} is listed twice");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::check;

    #[test]
    fn accepts_names_of_the_name_server() {
        let long = format!("{0}.{0}.alan", "a".repeat(63));
        for name in ["minecraft.treehouse.alan", "a-b.c--d.alan", "7.8.alan", &long] {
            check(name).unwrap();
        }
    }

    #[test]
    fn refuses_everything_else() {
        let long = format!("{}.b.alan", "a".repeat(64));
        for name in [
            "",
            "alan",
            ".alan",
            "alan.",
            "my-game.alan",
            "my-game.alan.",
            "example.com",
            "notalan",
            "my-game.alan.evil.com",
            "my-game.notalan",
            "*.alan",
            "*.treehouse.alan",
            "m*.alan",
            "a.b.c.alan",
            "a..alan",
            "-a.alan",
            "a-.alan",
            "a_b.alan",
            "My-game.alan",
            "my-game.ALAN",
            "xn--mygame-7ya.alan",
            "ab--c.alan",
            "mеtin2.alan",
            "my-game.alan ",
            " my-game.alan",
            "my-game.alan\n",
            "my-game\0.alan",
            "10.213.0.1",
            "::1",
            "a@my-game.alan",
            "https://my-game.alan",
            "my-game.alan/x",
            &long,
        ] {
            assert!(check(name).is_err(), "{name:?}");
        }
    }
}
