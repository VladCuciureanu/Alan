//! Codes and display names.

mod common;

use alan_core::{
    Refused,
    code::{InviteCode, encode_backup, parse_backup},
    text::{check_display_name, clean_display_name, look},
};
use common::*;

#[test]
fn invite_codes() {
    let code = InviteCode {
        room: id(ROOM),
        key: key(INVITE),
    };
    let text = code.encode();
    assert_eq!(text.replace('-', "").len(), 108);
    let same = |typed: &str| {
        let c = InviteCode::parse(typed).unwrap_or_else(|e| panic!("{typed}: {e}"));
        assert_eq!((c.room, c.key.to_bytes()), (code.room, code.key.to_bytes()));
    };
    same(&text);
    same(&text.to_lowercase());
    same(&format!(" {} \n", text.replace('-', " ")));
    same(&text.replace('0', "O").replace('1', "l"));
    same(&code.link("alan.example"));
    same(&format!("alan://join#{text}"));

    for at in 0..text.len() {
        if text.as_bytes()[at] == b'-' {
            continue;
        }
        let mut wrong = text.clone().into_bytes();
        wrong[at] = if wrong[at] == b'7' { b'8' } else { b'7' };
        let wrong = String::from_utf8(wrong).unwrap();
        // The checksum has 16 bits; none of these happens to fit.
        assert_eq!(InviteCode::parse(&wrong).err(), Some(Refused::BadCode), "{at}");
    }
    let long = "0".repeat(2000);
    let backup = encode_backup(&key(ROOM));
    for wrong in ["", "#", "é", "U", &text[..text.len() - 1], &long, &backup] {
        assert_eq!(InviteCode::parse(wrong).err(), Some(Refused::BadCode), "{wrong}");
    }
    assert_eq!(parse_backup(&backup).unwrap().to_bytes(), key(ROOM).to_bytes());
    assert!(parse_backup(&text).is_err());
    assert!(!format!("{code:?}").contains(&"20".repeat(8)));
}

#[test]
fn display_names() {
    for (typed, clean) in [
        ("  Ana \t Maria\n", Some("Ana Maria")),
        ("Vl\u{200b}ad\u{202e}", Some("Vlad")),
        ("❤\u{fe0f}", Some("❤")),
        ("\u{200b} ", None),
    ] {
        assert_eq!(clean_display_name(typed).as_deref(), clean);
    }
    let long = clean_display_name(&"ab ".repeat(100)).unwrap();
    assert!(check_display_name(&long).is_ok());

    for (a, b) in [
        ("Vlad", "vlad"),
        ("Vlad", "V1ad"),
        ("Ivan", "lvan"),
        ("LISA", "lisa"),
        ("Ana Maria", "AnaMaria"),
        ("pаypal", "paypal"),
        ("é", "e\u{301}"),
        ("rnax", "max"),
    ] {
        assert_eq!(look(a), look(b), "{a} {b}");
    }
    assert_ne!(look("Ana"), look("Dan"));
}
