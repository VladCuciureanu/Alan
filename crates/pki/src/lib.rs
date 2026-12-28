//! Alan's certificate authority: a root and an intermediate that can only vouch for names under `.alan`.

pub mod files;
pub mod names;

use anyhow::{Context, Result, anyhow, bail, ensure};
use rcgen::{
    BasicConstraints, CertificateParams, CustomExtension, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer,
    KeyPair, KeyUsagePurpose, PublicKeyData, SanType, SerialNumber,
};
use ring::rand::{SecureRandom, SystemRandom};
use std::fs;
use std::path::{Path, PathBuf};
use time::{Duration, OffsetDateTime};
use x509_parser::prelude::{FromDer, GeneralName, X509Certificate};
use yasna::Tag;

pub const ROOT_CERT: &str = "root.crt";
pub const ROOT_KEY: &str = "root.key";
/// Key and certificate in one file, so that replacing both is one atomic step.
pub const INTERMEDIATE: &str = "intermediate.pem";
/// Key, certificate and intermediate in one file, for the same reason.
pub const SERVER: &str = "server.pem";

const ROOT_LIFE: Duration = Duration::days(3650);
const INTERMEDIATE_LIFE: Duration = Duration::days(730);
const SERVER_LIFE: Duration = Duration::days(90);
const RENEW_BEFORE: Duration = Duration::days(30);
/// Tolerates clocks that are a little slow.
const BACKDATE: Duration = Duration::hours(1);

/// A certificate as DER bytes.
#[derive(Clone, PartialEq)]
pub struct Cert(Vec<u8>);

impl Cert {
    pub fn x509(&self) -> Result<X509Certificate<'_>> {
        Ok(X509Certificate::from_der(&self.0)
            .context("damaged certificate")?
            .1)
    }

    pub fn not_after(&self) -> Result<OffsetDateTime> {
        Ok(self.x509()?.validity().not_after.to_datetime())
    }

    pub fn fingerprint(&self) -> String {
        let hash = ring::digest::digest(&ring::digest::SHA256, &self.0);
        hash.as_ref()
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":")
    }

    /// The domains that an authority may vouch for. Empty: there is no limit.
    pub fn permitted_domains(&self) -> Result<Vec<String>> {
        let cert = self.x509()?;
        let permitted = cert
            .name_constraints()?
            .and_then(|c| c.value.permitted_subtrees.as_ref());
        let domain = |name: &GeneralName| match name {
            GeneralName::DNSName(name) => Some(name.to_string()),
            _ => None,
        };
        Ok(permitted
            .into_iter()
            .flatten()
            .filter_map(|tree| domain(&tree.base))
            .collect())
    }

    pub fn names(&self) -> Result<Vec<String>> {
        let cert = self.x509()?;
        let Some(names) = cert.subject_alternative_name()? else {
            return Ok(vec![]);
        };
        let text = |name: &GeneralName| match name {
            GeneralName::DNSName(name) => name.to_string(),
            other => other.to_string(),
        };
        Ok(names.value.general_names.iter().map(text).collect())
    }
}

/// What a PEM file holds. Deliberately without `Debug`: it may contain a key.
pub struct Bundle {
    pub key: Option<KeyPair>,
    pub certs: Vec<Cert>,
}

pub fn read(path: &Path) -> Result<Bundle> {
    let text = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let mut bundle = Bundle {
        key: None,
        certs: vec![],
    };
    for block in pem::parse_many(text).with_context(|| format!("{} is damaged", path.display()))? {
        match block.tag() {
            "CERTIFICATE" => bundle.certs.push(Cert(block.into_contents())),
            "PRIVATE KEY" => {
                let key = KeyPair::try_from(block.contents());
                bundle.key = Some(key.map_err(|_| anyhow!("{}: unusable private key", path.display()))?);
            }
            other => bail!("{}: unexpected {other}", path.display()),
        }
    }
    Ok(bundle)
}

fn cert_pem(der: &[u8]) -> String {
    let lf = pem::EncodeConfig::new().set_line_ending(pem::LineEnding::LF);
    pem::encode_config(&pem::Pem::new("CERTIFICATE", der), lf)
}

/// A certificate with its key, able to sign others.
pub struct Authority {
    pub cert: Cert,
    pub key: KeyPair,
}

impl Authority {
    fn new(cert: Cert, key: KeyPair, now: OffsetDateTime) -> Result<Self> {
        let x509 = cert.x509()?;
        ensure!(x509.is_ca(), "this certificate cannot issue others");
        ensure!(
            x509.public_key().raw == key.subject_public_key_info(),
            "the key does not belong to the certificate"
        );
        ensure!(cert.not_after()? > now, "the issuing certificate has expired");
        Ok(Self { cert, key })
    }

    fn sign(&self, params: CertificateParams, key: &KeyPair) -> Result<Cert> {
        let issuer = Issuer::from_ca_cert_der(&self.cert.0.as_slice().into(), &self.key)?;
        Ok(Cert(params.signed_by(key, &issuer)?.der().to_vec()))
    }
}

pub fn load_root(dir: &Path, key_file: &Path, now: OffsetDateTime) -> Result<Authority> {
    let cert = read_root_cert(dir)?;
    let key = read(key_file)?
        .key
        .with_context(|| format!("{} holds no key", key_file.display()))?;
    Authority::new(cert, key, now).context("root")
}

fn read_root_cert(dir: &Path) -> Result<Cert> {
    let path = dir.join(ROOT_CERT);
    read(&path)?
        .certs
        .pop()
        .with_context(|| format!("{} holds no certificate", path.display()))
}

pub fn load_intermediate(dir: &Path, now: OffsetDateTime) -> Result<Authority> {
    let path = dir.join(INTERMEDIATE);
    let mut bundle = read(&path)?;
    let (Some(key), Some(cert)) = (bundle.key, bundle.certs.pop()) else {
        bail!("{} needs a key and a certificate", path.display());
    };
    let root = read_root_cert(dir)?;
    cert.x509()?
        .verify_signature(Some(root.x509()?.public_key()))
        .context("the intermediate does not come from the root in this folder")?;
    Authority::new(cert, key, now).context("intermediate; run `alan-pki intermediate`")
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow!("no random numbers from the system"))?;
    Ok(bytes)
}

fn random_hex() -> Result<String> {
    Ok(random::<8>()?.iter().map(|b| format!("{b:02x}")).collect())
}

fn params(now: OffsetDateTime, not_after: OffsetDateTime) -> Result<CertificateParams> {
    let mut serial = random::<16>()?;
    serial[0] = serial[0] & 0x7f | 0x40; // positive and always 16 bytes long
    let mut params = CertificateParams::default();
    params.serial_number = Some(SerialNumber::from_slice(&serial));
    params.not_before = now - BACKDATE;
    params.not_after = not_after;
    params.distinguished_name = Default::default();
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params.use_authority_key_identifier_extension = true;
    Ok(params)
}

fn ca_params(
    title: &str,
    path_length: u8,
    now: OffsetDateTime,
    not_after: OffsetDateTime,
) -> Result<CertificateParams> {
    let mut params = params(now, not_after)?;
    params.distinguished_name.push(DnType::OrganizationName, "Alan");
    params
        .distinguished_name
        .push(DnType::CommonName, format!("{title} {}", random_hex()?));
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(path_length));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    params.custom_extensions = vec![name_constraints()];
    Ok(params)
}

/// DNS names under `alan` only, and no IP address.
///
/// A kind of name that is not mentioned would be allowed without limit (RFC 5280, 4.2.1.10). E-mail addresses and
/// URIs are therefore permitted only at `invalid`, a domain that never exists. rcgen cannot express URIs here.
fn name_constraints() -> CustomExtension {
    const EMAIL: u64 = 1;
    const DNS: u64 = 2;
    const URI: u64 = 6;
    const IP: u64 = 7;
    let subtrees = |writer: yasna::DERWriter, tag, names: &[(u64, &[u8])]| {
        writer.write_tagged_implicit(Tag::context(tag), |w| {
            w.write_sequence(|w| {
                for (kind, value) in names {
                    w.next().write_sequence(|w| {
                        w.next()
                            .write_tagged_implicit(Tag::context(*kind), |w| w.write_bytes(value));
                    });
                }
            });
        });
    };
    let content = yasna::construct_der(|w| {
        w.write_sequence(|w| {
            subtrees(
                w.next(),
                0,
                &[(DNS, b"alan"), (EMAIL, b"invalid"), (URI, b"invalid")],
            );
            subtrees(w.next(), 1, &[(IP, &[0; 8]), (IP, &[0; 32])]); // address and mask: everything
        });
    });
    let mut extension = CustomExtension::from_oid_content(&[2, 5, 29, 30], content);
    extension.set_criticality(true);
    extension
}

/// Creates root and intermediate. Never overwrites.
pub fn init(dir: &Path, now: OffsetDateTime) -> Result<()> {
    for name in [ROOT_CERT, ROOT_KEY, INTERMEDIATE] {
        let path = dir.join(name);
        ensure!(
            !path.try_exists()?,
            "{} exists already; nothing was changed",
            path.display()
        );
    }
    fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let key = KeyPair::generate()?;
    let cert = ca_params("Alan root", 1, now, now + ROOT_LIFE)?.self_signed(&key)?;
    let root = Authority {
        cert: Cert(cert.der().to_vec()),
        key,
    };
    let intermediate = new_intermediate(&root, now)?;
    files::create(&dir.join(ROOT_KEY), &root.key.serialize_pem(), true)?;
    files::create(&dir.join(ROOT_CERT), &cert_pem(&root.cert.0), false)?;
    files::create(&dir.join(INTERMEDIATE), &intermediate, true)
}

/// Replaces the intermediate, using the root key.
pub fn renew_intermediate(dir: &Path, root_key: &Path, now: OffsetDateTime) -> Result<()> {
    let root = load_root(dir, root_key, now)?;
    files::replace_secret(&dir.join(INTERMEDIATE), &new_intermediate(&root, now)?)
}

fn new_intermediate(root: &Authority, now: OffsetDateTime) -> Result<String> {
    let not_after = (now + INTERMEDIATE_LIFE).min(root.cert.not_after()?);
    let key = KeyPair::generate()?;
    let cert = root.sign(ca_params("Alan intermediate", 0, now, not_after)?, &key)?;
    Ok(key.serialize_pem() + &cert_pem(&cert.0))
}

/// Issues a server certificate with a new key and writes `server.pem` in `out`. Returns its last day.
pub fn issue(ca: &Authority, names: &[String], out: &Path, now: OffsetDateTime) -> Result<OffsetDateTime> {
    names::check_all(names)?;
    let not_after = (now + SERVER_LIFE).min(ca.cert.not_after()?);
    let mut params = params(now, not_after)?;
    // The subject is for people only; programs read the names below. X.509 allows 64 characters here.
    if names[0].len() <= 64 {
        params
            .distinguished_name
            .push(DnType::CommonName, names[0].as_str());
    }
    for name in names {
        params
            .subject_alt_names
            .push(SanType::DnsName(name.as_str().try_into()?));
    }
    params.is_ca = IsCa::ExplicitNoCa;
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    let key = KeyPair::generate()?;
    let cert = ca.sign(params, &key)?;
    fs::create_dir_all(out).with_context(|| format!("cannot create {}", out.display()))?;
    let text = key.serialize_pem() + &cert_pem(&cert.0) + &cert_pem(&ca.cert.0);
    files::replace_secret(&out.join(SERVER), &text)?;
    Ok(not_after)
}

/// One line of the list file: `name[, name...] = folder`.
#[derive(Debug, PartialEq)]
pub struct Entry {
    pub names: Vec<String>,
    pub out: PathBuf,
}

/// Reads the list. Relative folders start at the folder of the list file. One bad line refuses the whole list.
pub fn read_list(path: &Path) -> Result<Vec<Entry>> {
    let text = fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    let base = path.parent().unwrap_or(Path::new(""));
    let mut entries: Vec<Entry> = vec![];
    for (number, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let entry =
            parse_line(line, base).with_context(|| format!("{} line {}", path.display(), number + 1))?;
        ensure!(
            entries.iter().all(|e| e.out != entry.out),
            "{} is listed twice",
            entry.out.display()
        );
        entries.push(entry);
    }
    Ok(entries)
}

fn parse_line(line: &str, base: &Path) -> Result<Entry> {
    let (names, out) = line.split_once('=').context("expected: name = folder")?;
    let names: Vec<String> = names.split(',').map(|n| n.trim().to_owned()).collect();
    names::check_all(&names)?;
    ensure!(!out.trim().is_empty(), "no folder given");
    Ok(Entry {
        names,
        out: base.join(out.trim()),
    })
}

/// Why this entry needs a new certificate, or `None`.
pub fn due(ca: &Authority, entry: &Entry, now: OffsetDateTime) -> Result<Option<String>> {
    let path = entry.out.join(SERVER);
    if !path.try_exists()? {
        return Ok(Some("new".into()));
    }
    let bundle = read(&path)?;
    let [cert, issuer] = &bundle.certs[..] else {
        bail!(
            "{} was not written by alan-pki; move it away first",
            path.display()
        );
    };
    let not_after = cert.not_after()?;
    Ok(if *issuer != ca.cert {
        Some("the intermediate changed".into())
    } else if cert.names()? != entry.names {
        Some("the names changed".into())
    // A certificate cannot outlast the intermediate, so near its end a new one would be no better.
    } else if not_after - now < RENEW_BEFORE && not_after < ca.cert.not_after()? {
        Some(format!("{} days were left", (not_after - now).whole_days()))
    } else {
        None
    })
}
