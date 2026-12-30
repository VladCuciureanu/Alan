//! The certificate authority that every Alan makes for his own PC. It can only vouch for names under `.alan`, and only this PC
//! trusts it.

pub mod names;

use anyhow::{Context, Result, anyhow, bail, ensure};
use rcgen::{
    BasicConstraints, CertificateParams, CustomExtension, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer,
    KeyPair, KeyUsagePurpose, PKCS_ECDSA_P256_SHA256, PublicKeyData, SanType, SerialNumber,
    SubjectPublicKeyInfo,
};
use ring::rand::{SecureRandom, SystemRandom};
use time::Duration;
pub use time::OffsetDateTime;
use x509_parser::prelude::{FromDer, GeneralName, X509Certificate};
use yasna::Tag;

const AUTHORITY_LIFE: Duration = Duration::days(3650);
/// Time enough for a PC that is rarely on to make a new one.
const AUTHORITY_ENDS_SOON: Duration = Duration::days(365);
const SITE_LIFE: Duration = Duration::days(14);
/// Tolerates clocks that are a little slow.
const BACKDATE: Duration = Duration::hours(1);
/// How a public key on the curve P-256 begins, which all browsers take: what kind it is, and that the point is not compressed.
const P256: &[u8] = &[
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86,
    0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00, 0x04,
];

/// A certificate as DER bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cert(pub Vec<u8>);

impl Cert {
    /// The first one of a PEM file, in which nothing but certificates may be.
    pub fn from_pem(text: &str) -> Result<Self> {
        let blocks = pem::parse_many(text).context("damaged certificate")?;
        ensure!(
            blocks.iter().all(|b| b.tag() == "CERTIFICATE"),
            "there is more than certificates"
        );
        let first = blocks.into_iter().next().context("no certificate")?;
        Ok(Cert(first.into_contents()))
    }

    pub fn pem(&self) -> String {
        let lf = pem::EncodeConfig::new().set_line_ending(pem::LineEnding::LF);
        pem::encode_config(&pem::Pem::new("CERTIFICATE", self.0.as_slice()), lf)
    }

    pub fn x509(&self) -> Result<X509Certificate<'_>> {
        let (rest, cert) = X509Certificate::from_der(&self.0).context("damaged certificate")?;
        ensure!(rest.is_empty(), "damaged certificate");
        Ok(cert)
    }

    pub fn not_after(&self) -> Result<OffsetDateTime> {
        Ok(self.x509()?.validity().not_after.to_datetime())
    }

    /// Of the whole certificate, by SHA-256.
    pub fn fingerprint(&self) -> [u8; 32] {
        let hash = ring::digest::digest(&ring::digest::SHA256, &self.0);
        hash.as_ref().try_into().expect("SHA-256 has 32 bytes")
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
}

/// The key of a site, which each player's own authority vouches for.
pub struct SiteKey(KeyPair);

impl SiteKey {
    pub fn new() -> Result<Self> {
        Ok(SiteKey(new_key()?))
    }

    pub fn public(&self) -> Vec<u8> {
        self.0.subject_public_key_info()
    }

    /// PKCS #8, as DER.
    pub fn private(&self) -> Vec<u8> {
        self.0.serialize_der()
    }

    pub fn fits(&self, cert: &Cert) -> Result<bool> {
        Ok(cert.x509()?.public_key().raw == self.public())
    }
}

/// What signs certificates day to day. The key of the root itself is gone since its first and only signature, so whoever steals this
/// one is bound by two certificates that allow nothing but `.alan`.
pub struct Authority {
    pub root: Cert,
    issuing: Cert,
    key: KeyPair,
}

impl Authority {
    pub fn create(now: OffsetDateTime) -> Result<Self> {
        let not_after = now + AUTHORITY_LIFE;
        let root_key = new_key()?;
        let root = authority_params("Alan on this PC", 1, now, not_after)?.self_signed(&root_key)?;
        let root = Cert(root.der().to_vec());
        let key = new_key()?;
        let issuing = authority_params("Alan on this PC, sites", 0, now, not_after)?;
        let issuing = sign(issuing, &key, &root, &root_key)?;
        Ok(Authority { root, issuing, key })
    }

    /// Secret. The root is not in it.
    pub fn secret_pem(&self) -> String {
        self.key.serialize_pem() + &self.issuing.pem()
    }

    pub fn from_pem(root: &str, secret: &str) -> Result<Self> {
        let root = Cert::from_pem(root)?;
        let blocks = pem::parse_many(secret).context("damaged key")?;
        let [key, issuing] = &blocks[..] else {
            bail!("a key and a certificate are needed");
        };
        ensure!(
            (key.tag(), issuing.tag()) == ("PRIVATE KEY", "CERTIFICATE"),
            "a key and a certificate are needed"
        );
        let key = KeyPair::try_from(key.contents()).map_err(|_| anyhow!("damaged key"))?;
        let issuing = Cert(issuing.contents().to_vec());
        {
            let x509 = issuing.x509()?;
            x509.verify_signature(Some(root.x509()?.public_key()))
                .context("the two certificates do not belong together")?;
            ensure!(
                x509.public_key().raw == key.subject_public_key_info(),
                "the key belongs to another certificate"
            );
        }
        for cert in [&root, &issuing] {
            ensure!(cert.permitted_domains()? == ["alan"], "not limited to .alan");
        }
        Ok(Authority { root, issuing, key })
    }

    pub fn ends_soon(&self, now: OffsetDateTime) -> bool {
        let end = self.issuing.not_after();
        end.map_or(true, |end| end - now < AUTHORITY_ENDS_SOON)
    }

    /// For the holder of a key, of which only the public half is known here. Answers with the site's certificate and the one that
    /// signed it.
    pub fn certify(&self, public_key: &[u8], names: &[String], now: OffsetDateTime) -> Result<Vec<Cert>> {
        names::check_all(names)?;
        ensure!(
            public_key.len() == P256.len() + 64 && public_key.starts_with(P256),
            "not a key on the curve P-256"
        );
        let key = SubjectPublicKeyInfo::from_der(public_key)?;
        let mut params = params(now, now + SITE_LIFE)?;
        // The subject is for people only; programs read the names below. X.509 allows 64 characters here.
        if names[0].len() <= 64 {
            params
                .distinguished_name
                .push(DnType::CommonName, names[0].as_str());
        }
        for name in names {
            let name = SanType::DnsName(name.as_str().try_into()?);
            params.subject_alt_names.push(name);
        }
        params.is_ca = IsCa::ExplicitNoCa;
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        Ok(vec![
            sign(params, &key, &self.issuing, &self.key)?,
            self.issuing.clone(),
        ])
    }
}

fn new_key() -> Result<KeyPair> {
    Ok(KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)?)
}

fn sign(params: CertificateParams, key: &impl PublicKeyData, by: &Cert, with: &KeyPair) -> Result<Cert> {
    let issuer = Issuer::from_ca_cert_der(&by.0.as_slice().into(), with)?;
    Ok(Cert(params.signed_by(key, &issuer)?.der().to_vec()))
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow!("no random numbers from the system"))?;
    Ok(bytes)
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

fn authority_params(
    title: &str,
    path_length: u8,
    now: OffsetDateTime,
    not_after: OffsetDateTime,
) -> Result<CertificateParams> {
    let mut params = params(now, not_after)?;
    let number: String = random::<4>()?.iter().map(|b| format!("{b:02x}")).collect();
    params.distinguished_name.push(DnType::OrganizationName, "Alan");
    params
        .distinguished_name
        .push(DnType::CommonName, format!("{title} {number}"));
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
