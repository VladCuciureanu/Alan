use alan_pki::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use time::{Duration, OffsetDateTime};
use x509_parser::prelude::{GeneralSubtree, X509Certificate, X509Version};

fn setup() -> (tempfile::TempDir, PathBuf, OffsetDateTime) {
    let temp = tempfile::tempdir().unwrap();
    let ca = temp.path().join("ca");
    let now = OffsetDateTime::now_utc();
    init(&ca, now).unwrap();
    (temp, ca, now)
}

fn alan_pki(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_alan-pki"))
        .args(args)
        .output()
        .unwrap()
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn all(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned() + &String::from_utf8_lossy(&output.stderr)
}

/// The base64 lines of the private keys in a file.
fn key_lines(path: &Path) -> Vec<String> {
    let text = fs::read_to_string(path).unwrap();
    let key = text
        .split("-----BEGIN PRIVATE KEY-----")
        .nth(1)
        .unwrap()
        .split("-----END")
        .next()
        .unwrap();
    key.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn authorities_have_the_agreed_limits() {
    let (_temp, ca, now) = setup();
    let root = read(&ca.join(ROOT_CERT)).unwrap();
    assert!(root.key.is_none());
    let intermediate = read(&ca.join(INTERMEDIATE)).unwrap();
    for (cert, path_length, days) in [(&root.certs[0], 1, 3650), (&intermediate.certs[0], 0, 730)] {
        let x = cert.x509().unwrap();
        assert_eq!(x.version(), X509Version::V3);
        let basic = x.basic_constraints().unwrap().unwrap();
        assert!(basic.critical && basic.value.ca);
        assert_eq!(basic.value.path_len_constraint, Some(path_length));
        let usage = x.key_usage().unwrap().unwrap();
        assert!(usage.critical);
        assert_eq!(usage.value.flags, 1 << 5, "certificate signing only");
        only_server_auth(&x);

        let limits = x.name_constraints().unwrap().unwrap();
        assert!(limits.critical);
        let bases = |trees: &Option<Vec<GeneralSubtree>>| -> Vec<String> {
            trees
                .as_ref()
                .unwrap()
                .iter()
                .map(|t| format!("{:?}", t.base))
                .collect()
        };
        assert_eq!(
            bases(&limits.value.permitted_subtrees),
            [
                r#"DNSName("alan")"#,
                r#"RFC822Name("invalid")"#,
                r#"URI("invalid")"#
            ]
        );
        assert_eq!(
            bases(&limits.value.excluded_subtrees),
            [
                format!("IPAddress({:?})", [0u8; 8]),
                format!("IPAddress({:?})", [0u8; 32])
            ]
        );
        lifetime(&x, now, days);
    }
}

fn only_server_auth(x: &X509Certificate) {
    let usage = x.extended_key_usage().unwrap().unwrap().value;
    assert!(usage.server_auth);
    assert!(!(usage.any || usage.client_auth || usage.code_signing || usage.email_protection));
    assert!(!(usage.time_stamping || usage.ocsp_signing) && usage.other.is_empty());
}

fn lifetime(x: &X509Certificate, now: OffsetDateTime, days: i64) {
    let (from, until) = (
        x.validity().not_before.timestamp(),
        x.validity().not_after.timestamp(),
    );
    assert_eq!(from, (now - Duration::hours(1)).unix_timestamp());
    assert_eq!(until, (now + Duration::days(days)).unix_timestamp());
}

#[test]
fn server_certificates() {
    let (temp, ca, now) = setup();
    let authority = load_intermediate(&ca, now).unwrap();
    let names = [
        "my-game.treehouse.alan".to_string(),
        "minecraft.treehouse.alan".to_string(),
    ];
    let mut serials = vec![];
    let mut keys = vec![];
    for _ in 0..20 {
        issue(&authority, &names, temp.path(), now).unwrap();
        let bundle = read(&temp.path().join(SERVER)).unwrap();
        assert!(bundle.key.is_some());
        assert_eq!(bundle.certs.len(), 2);
        assert!(bundle.certs[1] == authority.cert);
        let x = bundle.certs[0].x509().unwrap();
        assert!(!x.is_ca());
        assert_eq!(bundle.certs[0].names().unwrap(), names);
        let usage = x.key_usage().unwrap().unwrap();
        assert!(usage.critical && usage.value.flags == 1, "digital signature only");
        only_server_auth(&x);
        lifetime(&x, now, 90);
        assert_eq!(x.raw_serial().len(), 16);
        serials.push(x.raw_serial().to_vec());
        keys.push(x.public_key().raw.to_vec());
    }
    for list in [&mut serials, &mut keys] {
        list.sort();
        list.dedup();
        assert_eq!(list.len(), 20);
    }
    // No temporary file stays behind.
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 2);

    let longest = format!("{0}.{0}.alan", "a".repeat(32));
    issue(&authority, &[longest], temp.path(), now).unwrap();
}

#[test]
fn refuses_foreign_names() {
    let (temp, ca, now) = setup();
    let authority = load_intermediate(&ca, now).unwrap();
    let out = temp.path().join("out");
    for names in [
        &["my-game.treehouse.alan", "example.com"][..],
        &["my-game.treehouse.alan", "my-game.treehouse.alan"],
        &["*.alan"],
        &[],
    ] {
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        assert!(issue(&authority, &names, &out, now).is_err(), "{names:?}");
    }
    assert!(!out.exists());
}

#[test]
fn init_never_overwrites() {
    for name in [ROOT_CERT, ROOT_KEY, INTERMEDIATE] {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join(name), "mine").unwrap();
        assert!(init(temp.path(), OffsetDateTime::now_utc()).is_err());
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
        assert_eq!(fs::read_to_string(temp.path().join(name)).unwrap(), "mine");
    }
}

#[test]
fn intermediate_needs_the_right_root_key() {
    let (temp, ca, now) = setup();
    let before = fs::read(ca.join(INTERMEDIATE)).unwrap();
    let other = temp.path().join("other");
    init(&other, now).unwrap();
    assert!(renew_intermediate(&ca, &other.join(ROOT_KEY), now).is_err());
    assert!(renew_intermediate(&ca, &ca.join(INTERMEDIATE), now).is_err());
    assert!(before == fs::read(ca.join(INTERMEDIATE)).unwrap());

    // From the password manager, at another place.
    let elsewhere = temp.path().join("from elsewhere.txt");
    fs::rename(ca.join(ROOT_KEY), &elsewhere).unwrap();
    renew_intermediate(&ca, &elsewhere, now).unwrap();
    assert!(before != fs::read(ca.join(INTERMEDIATE)).unwrap());
    load_intermediate(&ca, now).unwrap();

    // Files of two authorities mixed up.
    fs::copy(other.join(ROOT_CERT), ca.join(ROOT_CERT)).unwrap();
    assert!(load_intermediate(&ca, now).is_err());
}

#[test]
fn nothing_outlasts_its_issuer() {
    let (temp, ca, now) = setup();
    let late = now + Duration::days(700);
    let authority = load_intermediate(&ca, late).unwrap();
    let names = vec!["my-game.treehouse.alan".to_string()];
    let until = issue(&authority, &names, temp.path(), late).unwrap();
    assert_eq!(until, authority.cert.not_after().unwrap());
    // Less than 30 days left, but a new one would end on the same day.
    let entry = Entry {
        names,
        out: temp.path().into(),
    };
    assert_eq!(due(&authority, &entry, late + Duration::days(5)).unwrap(), None);

    let later = now + Duration::days(3000);
    assert!(load_intermediate(&ca, later).is_err());
    renew_intermediate(&ca, &ca.join(ROOT_KEY), later).unwrap();
    let root = read(&ca.join(ROOT_CERT)).unwrap().certs[0].not_after().unwrap();
    assert_eq!(
        load_intermediate(&ca, later).unwrap().cert.not_after().unwrap(),
        root
    );
    assert!(renew_intermediate(&ca, &ca.join(ROOT_KEY), now + Duration::days(3651)).is_err());
}

#[test]
fn renews_only_what_is_due() {
    let (temp, ca, now) = setup();
    let authority = load_intermediate(&ca, now).unwrap();
    let mut entry = Entry {
        names: vec!["my-game.treehouse.alan".into()],
        out: temp.path().join("m"),
    };
    assert_eq!(due(&authority, &entry, now).unwrap().as_deref(), Some("new"));
    issue(&authority, &entry.names, &entry.out, now).unwrap();
    assert_eq!(due(&authority, &entry, now).unwrap(), None);
    assert_eq!(due(&authority, &entry, now + Duration::days(59)).unwrap(), None);
    assert!(
        due(&authority, &entry, now + Duration::days(61))
            .unwrap()
            .is_some()
    );
    assert!(
        due(&authority, &entry, now + Duration::days(95))
            .unwrap()
            .is_some()
    );

    entry.names.push("b.a.alan".into());
    assert!(due(&authority, &entry, now).unwrap().is_some());
    entry.names.pop();
    renew_intermediate(&ca, &ca.join(ROOT_KEY), now).unwrap();
    assert!(
        due(&load_intermediate(&ca, now).unwrap(), &entry, now)
            .unwrap()
            .is_some()
    );

    fs::write(entry.out.join(SERVER), "something else").unwrap();
    assert!(due(&authority, &entry, now).is_err());
}

#[test]
fn list_file() {
    let temp = tempfile::tempdir().unwrap();
    let list = temp.path().join("list.txt");
    let absolute = temp.path().join("with space");
    let good = format!(
        "\u{feff}# games\r\n\r\nmy-game.treehouse.alan = my-game\r\na.b.alan, c.b.alan = {}\r\n",
        absolute.display()
    );
    fs::write(&list, good).unwrap();
    let entries = read_list(&list).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(
        entries[0],
        Entry {
            names: vec!["my-game.treehouse.alan".into()],
            out: temp.path().join("my-game")
        }
    );
    assert_eq!(
        entries[1],
        Entry {
            names: vec!["a.b.alan".into(), "c.b.alan".into()],
            out: absolute
        }
    );
    for bad in [
        "my-game.treehouse.alan",
        "my-game.treehouse.alan =",
        "= x",
        "example.com = x",
        "a.b.alan = x\nb.b.alan = x",
    ] {
        fs::write(&list, bad).unwrap();
        assert!(read_list(&list).is_err(), "{bad}");
    }
}

#[test]
fn command_line_and_no_key_in_its_output() {
    let temp = tempfile::tempdir().unwrap();
    let ca = temp.path().join("ca");
    let out = temp.path().join("my-game");
    let list = temp.path().join("list.txt");
    fs::write(
        &list,
        "my-game.treehouse.alan = my-game\nminecraft.treehouse.alan = minecraft\n",
    )
    .unwrap();
    let mut seen = String::new();
    let mut secrets = vec![];
    let mut run = |args: &[&str], works: bool| {
        let output = alan_pki(args);
        let text = all(&output);
        assert_eq!(output.status.success(), works, "{args:?}: {text}");
        seen += &text;
        text
    };
    run(&["init", text(&ca)], true);
    secrets.extend(key_lines(&ca.join(ROOT_KEY)));
    run(&["init", text(&ca)], false);
    run(
        &[
            "issue",
            "--dir",
            text(&ca),
            "--name",
            "my-game.treehouse.alan",
            "--out",
            text(&out),
        ],
        true,
    );
    secrets.extend(key_lines(&out.join(SERVER)));
    run(
        &[
            "issue",
            "--dir",
            text(&ca),
            "--name",
            "example.com",
            "--out",
            text(&out),
        ],
        false,
    );
    let renew = ["renew-all", "--dir", text(&ca), "--list", text(&list)];
    let first = run(&renew, true);
    assert!(
        first.contains("minecraft.treehouse.alan") && first.contains("1 changed, 1 unchanged"),
        "{first}"
    );
    assert!(run(&renew, true).contains("0 changed, 2 unchanged"));
    secrets.extend(key_lines(&ca.join(INTERMEDIATE)));
    run(&["intermediate", "--dir", text(&ca)], true);
    // One damaged entry does not keep the others from being renewed.
    fs::write(out.join(SERVER), "damaged").unwrap();
    assert!(run(&renew, false).contains("1 changed, 0 unchanged, 1 failed"));
    assert!(run(&["show", text(&ca)], true).contains("names under: alan"));
    run(&["show", text(&ca.join(ROOT_KEY))], true);
    secrets.extend(key_lines(&ca.join(INTERMEDIATE)));
    assert!(!seen.contains("PRIVATE KEY"));
    for secret in secrets {
        assert!(!seen.contains(&secret));
    }
}

#[cfg(unix)]
#[test]
fn keys_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let (temp, ca, now) = setup();
    issue(
        &load_intermediate(&ca, now).unwrap(),
        &["my-game.treehouse.alan".into()],
        temp.path(),
        now,
    )
    .unwrap();
    for path in [ca.join(ROOT_KEY), ca.join(INTERMEDIATE), temp.path().join(SERVER)] {
        assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[cfg(windows)]
#[test]
fn keys_are_private() {
    let (temp, ca, now) = setup();
    let server = temp.path().join(SERVER);
    fs::write(&server, "older file that everybody may read").unwrap();
    issue(
        &load_intermediate(&ca, now).unwrap(),
        &["my-game.treehouse.alan".into()],
        temp.path(),
        now,
    )
    .unwrap();
    renew_intermediate(&ca, &ca.join(ROOT_KEY), now).unwrap();
    let powershell = |script: String| {
        let output = Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", all(&output));
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let user = powershell("[Security.Principal.WindowsIdentity]::GetCurrent().User.Value".into());
    for path in [ca.join(ROOT_KEY), ca.join(INTERMEDIATE), server] {
        // .NET directly: Get-Acl may fail to load when another PowerShell started the tests.
        let sddl = powershell(format!(
            "(New-Object IO.FileInfo '{}').GetAccessControl('Access').Sddl",
            path.display()
        ));
        let (flags, rules) = sddl.split_once('(').unwrap();
        assert!(flags.starts_with("D:P"), "inherits: {sddl}");
        let mut rules: Vec<&str> = rules.trim_end_matches(')').split(")(").collect();
        rules.sort();
        let mut expected = [
            format!("A;;FA;;;{user}"),
            "A;;FA;;;BA".into(),
            "A;;FA;;;SY".into(),
        ];
        expected.sort();
        assert_eq!(rules, expected);
    }
}
