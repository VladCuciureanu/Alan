//! Certificates against real verifiers. The bad ones are signed here directly with the tool's keys, past its
//! checks: what counts is that browsers and libraries refuse them, even if a key was stolen.

use alan_pki::{INTERMEDIATE, ROOT_CERT, ROOT_KEY, SERVER};
use rcgen::*;
use rustls::client::WebPkiServerVerifier;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime, pem::PemObject};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use time::{Duration, OffsetDateTime};

type Signer = Issuer<'static, KeyPair>;

struct Case {
    name: &'static str,
    host: &'static str,
    purpose: &'static str,
    accept: bool,
}

struct Builder {
    dir: PathBuf,
    cases: Vec<Case>,
}

impl Builder {
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        name: &'static str,
        host: &'static str,
        accept: bool,
        root: &str,
        chain: &str,
        leaf: &str,
        key: &str,
    ) {
        for (part, text) in [
            ("root.pem", root),
            ("chain.pem", chain),
            ("leaf.pem", leaf),
            ("key", key),
        ] {
            std::fs::write(self.dir.join(format!("{name}.{part}")), text).unwrap();
        }
        let purpose = if name.ends_with("-code") { "code" } else { "server" };
        self.cases.push(Case {
            name,
            host,
            purpose,
            accept,
        });
    }
}

fn dns(name: &str) -> SanType {
    SanType::DnsName(name.try_into().unwrap())
}

/// Like a certificate of the tool, but with any names.
fn leaf(sans: &[SanType]) -> CertificateParams {
    let mut p = CertificateParams::default();
    let now = OffsetDateTime::now_utc();
    p.not_before = now - Duration::minutes(30);
    p.not_after = now + Duration::days(60);
    p.distinguished_name = DistinguishedName::new();
    p.distinguished_name.push(DnType::OrganizationName, "Test");
    p.subject_alt_names = sans.to_vec();
    p.is_ca = IsCa::ExplicitNoCa;
    p.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    p.use_authority_key_identifier_extension = true;
    p
}

/// An authority without any limits.
fn free_ca(name: &str) -> CertificateParams {
    let mut p = leaf(&[]);
    p.distinguished_name.push(DnType::CommonName, name);
    p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    p.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    p.extended_key_usages = vec![];
    p
}

fn certs(path: &Path) -> Vec<String> {
    let blocks = pem::parse_many(std::fs::read(path).unwrap()).unwrap();
    blocks
        .iter()
        .filter(|b| b.tag() == "CERTIFICATE")
        .map(pem::encode)
        .collect()
}

fn signer(cert: &str, key_file: &Path) -> Signer {
    Issuer::from_ca_cert_pem(cert, alan_pki::read(key_file).unwrap().key.unwrap()).unwrap()
}

fn build(dir: &Path) -> Vec<Case> {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
    let mut b = Builder {
        dir: dir.to_owned(),
        cases: vec![],
    };
    let now = OffsetDateTime::now_utc();

    let ca = dir.join("ca");
    alan_pki::init(&ca, now).unwrap();
    let root = certs(&ca.join(ROOT_CERT)).concat();
    let inter = certs(&ca.join(INTERMEDIATE)).concat();
    let root_signer = signer(&root, &ca.join(ROOT_KEY));
    let inter_signer = signer(&inter, &ca.join(INTERMEDIATE));

    // From the tool itself.
    let authority = alan_pki::load_intermediate(&ca, now).unwrap();
    for (name, host) in [
        ("ok-name", "my-game.treehouse.alan"),
        ("ok-room", "minecraft.treehouse.alan"),
    ] {
        let out = ca.join(name);
        alan_pki::issue(&authority, &[host.into()], &out, now).unwrap();
        let file = out.join(SERVER);
        let key = alan_pki::read(&file).unwrap().key.unwrap().serialize_pem();
        let [cert, chain] = &certs(&file)[..] else {
            panic!()
        };
        b.add(name, host, true, &root, chain, cert, &key);
        if name == "ok-name" {
            b.add(
                "bad-other-host",
                "other.treehouse.alan",
                false,
                &root,
                chain,
                cert,
                &key,
            );
        }
    }

    // The same bad names from an authority without limits are accepted: proof that the limits refuse them.
    let free_key = KeyPair::generate().unwrap();
    let free_root = free_ca("Free root").self_signed(&free_key).unwrap().pem();
    let free_signer = Issuer::new(free_ca("Free root"), free_key);
    let key = KeyPair::generate().unwrap();
    let free_inter = free_ca("Free intermediate")
        .signed_by(&key, &free_signer)
        .unwrap()
        .pem();
    let free_inter_signer = Issuer::new(free_ca("Free intermediate"), key);

    let ip = |text: &str| SanType::IpAddress(text.parse().unwrap());
    let email = SanType::Rfc822Name("someone@example.com".try_into().unwrap());
    let uri = SanType::URI("https://example.com/".try_into().unwrap());
    let mut signed =
        |name, host, accept, params: &CertificateParams, signer: &Signer, root: &str, chain: &str| {
            let key = KeyPair::generate().unwrap();
            let cert = params.signed_by(&key, signer).unwrap().pem();
            b.add(name, host, accept, root, chain, &cert, &key.serialize_pem());
        };
    for (bad, control, host, sans) in [
        (
            "bad-domain",
            "control-domain",
            "example.com",
            vec![dns("example.com")],
        ),
        (
            "bad-lookalike",
            "control-lookalike",
            "notalan",
            vec![dns("notalan")],
        ),
        (
            "bad-suffix",
            "control-suffix",
            "my-game.treehouse.alan.evil.com",
            vec![dns("my-game.treehouse.alan.evil.com")],
        ),
        (
            "bad-mixed",
            "control-mixed",
            "my-game.treehouse.alan",
            vec![dns("my-game.treehouse.alan"), dns("example.com")],
        ),
        ("bad-ipv4", "control-ipv4", "127.0.0.1", vec![ip("127.0.0.1")]),
        ("bad-ipv6", "control-ipv6", "::1", vec![ip("::1")]),
        (
            "bad-email",
            "control-email",
            "my-game.treehouse.alan",
            vec![dns("my-game.treehouse.alan"), email],
        ),
        (
            "bad-uri",
            "control-uri",
            "my-game.treehouse.alan",
            vec![dns("my-game.treehouse.alan"), uri],
        ),
    ] {
        signed(bad, host, false, &leaf(&sans), &inter_signer, &root, &inter);
        signed(
            control,
            host,
            true,
            &leaf(&sans),
            &free_inter_signer,
            &free_root,
            &free_inter,
        );
    }

    let mut expired = leaf(&[dns("my-game.treehouse.alan")]);
    expired.not_before -= Duration::days(1);
    expired.not_after = now - Duration::minutes(1);
    signed(
        "bad-expired",
        "my-game.treehouse.alan",
        false,
        &expired,
        &inter_signer,
        &root,
        &inter,
    );

    let mut client = leaf(&[dns("my-game.treehouse.alan")]);
    client.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
    signed(
        "bad-client",
        "my-game.treehouse.alan",
        false,
        &client,
        &inter_signer,
        &root,
        &inter,
    );

    // A stolen intermediate must not create further authorities.
    let mut sub =
        |name, host, parent: &Signer, parents: &str, leaf: &CertificateParams, accept, root: &str| {
            let key = KeyPair::generate().unwrap();
            let cert = free_ca(name).signed_by(&key, parent).unwrap().pem();
            let chain = cert + parents;
            signed(
                name,
                host,
                accept,
                leaf,
                &Issuer::new(free_ca(name), key),
                root,
                &chain,
            );
        };
    let good = leaf(&[dns("my-game.treehouse.alan")]);
    sub(
        "bad-sub-ca",
        "my-game.treehouse.alan",
        &inter_signer,
        &inter,
        &good,
        false,
        &root,
    );
    sub(
        "control-sub-ca",
        "my-game.treehouse.alan",
        &free_inter_signer,
        &free_inter,
        &good,
        true,
        &free_root,
    );

    // A stolen root key can create an intermediate without limits. The limits in the root itself still hold.
    let domain = leaf(&[dns("example.com")]);
    sub(
        "ok-root-only",
        "my-game.treehouse.alan",
        &root_signer,
        "",
        &good,
        true,
        &root,
    );
    sub(
        "bad-root-only",
        "example.com",
        &root_signer,
        "",
        &domain,
        false,
        &root,
    );
    let mut code = leaf(&[]);
    code.extended_key_usages = vec![ExtendedKeyUsagePurpose::CodeSigning];
    sub("bad-root-only-code", "-", &root_signer, "", &code, false, &root);
    signed("bad-code", "-", false, &code, &inter_signer, &root, &inter);
    signed(
        "control-code",
        "-",
        true,
        &code,
        &free_inter_signer,
        &free_root,
        &free_inter,
    );

    let list: String = b
        .cases
        .iter()
        .map(|c| format!("{} {} {}\n", c.name, c.host, c.purpose))
        .collect();
    std::fs::write(dir.join("cases.txt"), list).unwrap();
    b.cases
}

fn case_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(name)
}

/// Compares lines of the form `<verifier> <case> accept|refuse <reason>`.
fn compare(cases: &[Case], output: &str, verifiers: &[&str]) {
    println!("{output}");
    let mut wrong = vec![];
    for verifier in verifiers {
        for case in cases {
            let skipped = match *verifier {
                // OpenSSL does not look at the purposes of authorities when it checks code signatures.
                "openssl" => matches!(case.name, "bad-code" | "bad-root-only-code"),
                "vfychain" => case.purpose == "code" || case.name == "bad-other-host",
                "tstclnt" | "firefox" => case.purpose == "code" || case.host.contains(':'),
                _ => false,
            };
            if skipped {
                continue;
            }
            let start = format!("{verifier} {} ", case.name);
            let line = output
                .lines()
                .map(|l| format!("{l} "))
                .find(|l| l.starts_with(&start));
            let word = if case.accept { "accept" } else { "refuse" };
            if !line.as_ref().is_some_and(|l| l[start.len()..].starts_with(word)) {
                wrong.push(format!("{start}should be {word}: {line:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn rustls_webpki() {
    let dir = case_dir("rustls");
    let cases = build(&dir);
    let read = |case: &Case, part: &str| -> Vec<CertificateDer<'static>> {
        let file = dir.join(format!("{}.{part}.pem", case.name));
        CertificateDer::pem_file_iter(file)
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let mut output = String::new();
    let cases: Vec<Case> = cases.into_iter().filter(|c| c.purpose == "server").collect();
    for case in &cases {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(read(case, "root").remove(0)).unwrap();
        #[allow(deprecated)] // only signatures matter here, not key exchange
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
            .build()
            .unwrap();
        let result = rustls::client::danger::ServerCertVerifier::verify_server_cert(
            &*verifier,
            &read(case, "leaf")[0],
            &read(case, "chain"),
            &ServerName::try_from(case.host).unwrap(),
            &[],
            UnixTime::now(),
        );
        output += &match result {
            Ok(_) => format!("rustls {} accept\n", case.name),
            Err(error) => format!("rustls {} refuse {error}\n", case.name),
        };
    }
    compare(&cases, &output, &["rustls"]);
}

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    text
}

#[test]
#[ignore = "needs Docker; the first run downloads about 1 GB"]
fn openssl_go_nss_firefox() {
    let dir = case_dir("docker");
    let cases = build(&dir);
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/verifiers");
    run(Command::new("docker")
        .args(["build", "-q", "-t", "alan-pki-verify"])
        .arg(scripts));
    let mount = format!("{}:/cases:ro", dir.display());
    let output = run(Command::new("docker")
        .args(["run", "--rm", "--network", "none", "--name", "alan-pki-verify"])
        .args(["-v", &mount, "alan-pki-verify"]));
    compare(
        &cases,
        &output,
        &["openssl", "go", "vfychain", "tstclnt", "firefox"],
    );
}

#[test]
#[cfg(windows)]
#[ignore = "needs the .NET SDK 10"]
fn windows_cryptoapi() {
    let dir = case_dir("windows");
    let cases = build(&dir);
    // The build output belongs in the target folder.
    let program = dir.join("program");
    std::fs::create_dir_all(&program).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/verifiers/windows.cs"),
        program.join("windows.cs"),
    )
    .unwrap();
    let project = r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><OutputType>Exe</OutputType>
<TargetFramework>net10.0</TargetFramework><ImplicitUsings>enable</ImplicitUsings><Nullable>enable</Nullable>
<AllowUnsafeBlocks>true</AllowUnsafeBlocks></PropertyGroup></Project>"#;
    std::fs::write(program.join("verify.csproj"), project).unwrap();
    let output = run(Command::new("dotnet")
        .args(["run", "--project"])
        .arg(&program)
        .arg("--")
        .arg(&dir));
    compare(&cases, &output, &["windows"]);
}
