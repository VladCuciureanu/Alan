//! Codes and display names.

mod common;

use alan_core::{
    Refused,
    code::{Code, InviteCode, PassCode},
    desk::Desk,
    text::{check_display_name, clean_display_name, look, numbered, with_dash},
};
use common::*;

#[test]
fn invite_codes() {
    let code = InviteCode {
        room: id(ROOM),
        key: key(INVITE),
        desk: desk(),
    };
    let text = code.encode();
    assert_eq!(text.replace('-', "").len(), 178);
    let same = |typed: &str| {
        let c = InviteCode::parse(typed).unwrap_or_else(|e| panic!("{typed}: {e}"));
        assert_eq!((c.room, c.key.to_bytes()), (code.room, code.key.to_bytes()));
        assert_eq!(c.desk, code.desk);
    };
    same(&text);
    same(&text.to_lowercase());
    same(&format!(" {} \n", text.replace('-', " ")));
    same(&text.replace('0', "O").replace('1', "l"));
    same(&code.link());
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
    let backup = Code::RoomBackup {
        key: key(ROOM),
        desk: desk(),
    };
    let backup = backup.encode();
    for wrong in ["", "#", "é", "U", &text[..text.len() - 1], &long, &backup] {
        assert_eq!(InviteCode::parse(wrong).err(), Some(Refused::BadCode), "{wrong}");
    }
    assert!(!format!("{code:?}").contains(&"20".repeat(8)));
}

fn pass(name: &str, address: &str) -> Code {
    let address = address.into();
    Code::Pass(PassCode {
        key: key(0x31),
        name: name.into(),
        desk: Desk { address, ..desk() },
    })
}

fn all_codes() -> [Code; 5] {
    let (key, desk) = (key(0x31), desk());
    [
        Code::Invite(InviteCode {
            room: id(ROOM),
            key: key.clone(),
            desk: desk.clone(),
        }),
        pass("Ana’s front desk", &desk.address),
        Code::Setup {
            key: key.clone(),
            desk: desk.clone(),
        },
        Code::RoomBackup {
            key: key.clone(),
            desk: desk.clone(),
        },
        Code::OwnerBackup { key, desk },
    ]
}

#[test]
fn every_kind_of_code_is_read_as_what_it_is() {
    for code in all_codes() {
        let text = code.encode();
        let link = code.link();
        for good in [
            text.clone(),
            text.to_lowercase(),
            text.replace('-', "\n"),
            link.clone(),
            format!("{link}\n"),
            format!("{link}\r\n"),
            format!("  {link} "),
            format!("#{text}"),
            format!("alan://join/#{text}"),
        ] {
            assert_eq!(Code::parse(&good).as_ref(), Ok(&code), "{good}");
        }
        for bad in [
            format!("{link}\n\n"),
            format!("{link}\n{link}"),
            format!("{link} {link}"),
            format!("{link}#"),
            format!("\u{feff}{link}"),
            format!("see {link}"),
            format!("{link} thanks"),
            format!("https://evil.example/i#{text}"),
            format!("https://evil.example/{link}"),
            link.replace("https://", "http://"),
            link.replace("https://", "https://user@"),
            link.replace("/i#", "/#"),
            link.replace("/i#", "/i?x#"),
            format!("{link}{}", " ".repeat(5000)),
            "0".repeat(1001),
        ] {
            assert_eq!(Code::parse(&bad).err(), Some(Refused::BadCode), "{bad}");
        }
        assert!(!format!("{code:?}").contains(&"31".repeat(8)));
        if !matches!(code, Code::Invite(_)) {
            assert_eq!(InviteCode::parse(&text).err(), Some(Refused::BadCode));
        }
    }
}

#[test]
fn a_pass_with_a_name_that_misleads_is_refused() {
    let read = |name: &str| Code::parse(&pass(name, "https://desk.example.com").encode()).err();
    let long = "🎮".repeat(32);
    for good in ["a", "Ștefan 🎮", &long] {
        assert_eq!(read(good), None, "{good}");
    }
    let longer = "a".repeat(33);
    for bad in ["", " a", "a\u{202e}b", "a\nb", "a\u{200b}", &longer] {
        assert_eq!(read(bad), Some(Refused::BadDisplayName), "{bad:?}");
    }
    // The longest that there can be is still a code.
    let address = format!("https://{}.example", ["a".repeat(60).as_str(); 4].join("."));
    assert_eq!(
        Code::parse(&pass(&long, &address).link()),
        Ok(pass(&long, &address))
    );
}

#[test]
fn a_code_names_a_front_desk_on_the_internet() {
    let with = |address: &str| {
        let desk = Desk {
            address: address.into(),
            ..desk()
        };
        let code = InviteCode {
            room: id(ROOM),
            key: key(INVITE),
            desk,
        };
        InviteCode::parse(&code.encode()).map(|c| c.desk.address)
    };
    for good in ["https://alan.example:8443", "http://127.0.0.1:8791"] {
        assert_eq!(with(good).as_deref(), Ok(good));
    }
    for bad in [
        "http://alan.example",
        "https://192.168.1.1",
        "https://router",
        "https://a.example/x",
        "",
        "\n",
    ] {
        assert_eq!(with(bad), Err(Refused::BadDesk), "{bad}");
    }
    // Of the first Alan, and of a later one.
    let old = "05E9R-VFJC7-4WQ10-4ENVP-NBQWV-52B81-9JHYN-JHYDK-N5FF8-14GTF-F8881-040G2-08104-0G208-1040G-20810-40G20-81040-G2081-040G2-08103-BN0";
    assert_eq!(InviteCode::parse(old).err(), Some(Refused::OlderFormat));
}

#[test]
fn equal_names_get_numbers() {
    let shown = |names: &[&str]| {
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        numbered(&names, with_dash)
    };
    assert_eq!(
        shown(&["map", "map", "cat", "map"]),
        ["map", "map-2", "cat", "map-3"]
    );
    assert_eq!(shown(&["map", "map", "map-2"]), ["map", "map-3", "map-2"]);
    assert_eq!(
        shown(&["map-2", "map", "map", "map-2"]),
        ["map-2", "map", "map-3", "map-2-2"]
    );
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
