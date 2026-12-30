use alan_pki::*;
use time::{Duration, OffsetDateTime};
use x509_parser::prelude::{GeneralName, GeneralSubtree, ParsedExtension, X509Certificate, X509Version};

fn setup() -> (Authority, OffsetDateTime) {
    let now = OffsetDateTime::now_utc();
    (Authority::create(now).unwrap(), now)
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

fn names_in(x: &X509Certificate) -> Vec<String> {
    let mut found = vec![];
    for extension in x.extensions() {
        if let ParsedExtension::SubjectAlternativeName(names) = extension.parsed_extension() {
            found.extend(names.general_names.iter().map(|name| match name {
                GeneralName::DNSName(name) => name.to_string(),
                other => panic!("{other:?}"),
            }));
        }
    }
    found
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
fn authorities_have_the_agreed_limits() {
    let (authority, now) = setup();
    let site = SiteKey::new().unwrap();
    let chain = authority
        .certify(&site.public(), &names(&["a.b.alan"]), now)
        .unwrap();
    for (cert, path_length) in [(&authority.root, 1), (&chain[1], 0)] {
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
            let trees = trees.as_ref().unwrap().iter();
            trees.map(|t| format!("{:?}", t.base)).collect()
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
        lifetime(&x, now, 3650);
    }
}

#[test]
fn certificates_of_sites() {
    let (authority, now) = setup();
    let site = SiteKey::new().unwrap();
    let wanted = names(&["my-game.treehouse.alan", "minecraft.treehouse.alan"]);
    let mut serials = vec![];
    for _ in 0..20 {
        let chain = authority.certify(&site.public(), &wanted, now).unwrap();
        assert_eq!(chain.len(), 2);
        assert!(site.fits(&chain[0]).unwrap());
        assert!(!SiteKey::new().unwrap().fits(&chain[0]).unwrap());
        let x = chain[0].x509().unwrap();
        let issuing = chain[1].x509().unwrap();
        x.verify_signature(Some(issuing.public_key())).unwrap();
        assert!(!x.is_ca());
        assert_eq!(names_in(&x), wanted);
        let usage = x.key_usage().unwrap().unwrap();
        assert!(usage.critical && usage.value.flags == 1, "digital signature only");
        only_server_auth(&x);
        lifetime(&x, now, 14);
        assert_eq!(x.raw_serial().len(), 16);
        serials.push(x.raw_serial().to_vec());
    }
    serials.sort();
    serials.dedup();
    assert_eq!(serials.len(), 20);

    let longest = format!("{0}.{0}.alan", "a".repeat(63));
    authority.certify(&site.public(), &[longest], now).unwrap();
}

#[test]
fn refuses_foreign_names_and_other_keys() {
    let (authority, now) = setup();
    let key = SiteKey::new().unwrap().public();
    for wrong in [
        &["my-game.treehouse.alan", "example.com"][..],
        &["my-game.treehouse.alan", "my-game.treehouse.alan"],
        &["*.alan"],
        &[],
    ] {
        assert!(authority.certify(&key, &names(wrong), now).is_err(), "{wrong:?}");
    }
    let good = names(&["my-game.treehouse.alan"]);
    let mut other_curve = key.clone();
    other_curve[20] ^= 1;
    let mut longer = key.clone();
    longer.push(0);
    for wrong in [&[][..], &key[..key.len() - 1], &longer, &other_curve, &[0; 91]] {
        assert!(authority.certify(wrong, &good, now).is_err(), "{wrong:?}");
    }
}

#[test]
fn an_authority_is_stored_and_checked() {
    let (authority, now) = setup();
    let (root, secret) = (authority.root.pem(), authority.secret_pem());
    // The key of the root is nowhere.
    assert_eq!(secret.matches("PRIVATE KEY-----").count(), 2);
    let again = Authority::from_pem(&root, &secret).unwrap();
    assert_eq!(again.root, authority.root);
    let key = SiteKey::new().unwrap().public();
    let one = |a: &Authority| a.certify(&key, &names(&["a.b.alan"]), now).unwrap()[1].clone();
    assert_eq!(one(&again), one(&authority));

    let (other, _) = setup();
    for (root, secret) in [
        (other.root.pem(), secret.clone()),
        (root.clone(), String::new()),
        (root.clone(), root.clone()),
        (root.clone(), secret.replace("PRIVATE KEY", "CERTIFICATE")),
        (String::new(), secret.clone()),
        (secret.clone(), secret.clone()),
    ] {
        assert!(Authority::from_pem(&root, &secret).is_err());
    }
}

#[test]
fn a_new_authority_is_made_in_time() {
    let (authority, now) = setup();
    assert!(!authority.ends_soon(now));
    assert!(!authority.ends_soon(now + Duration::days(3280)));
    assert!(authority.ends_soon(now + Duration::days(3290)));
}
