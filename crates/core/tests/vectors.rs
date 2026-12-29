//! Generates `tests/vectors.json`, which other implementations check themselves against.
//!
//! Writes the file when `ALAN_WRITE_VECTORS` is set, and otherwise checks that it is up to date.

mod common;

use alan_core::{
    Refused, Secret,
    addresses::Address,
    code::{InviteCode, encode_backup},
    documents::{Join, Members, NameEntry, Registry, Rules, ShortName, Who, check_address, check_relay},
    envelope::{Envelope, MAX_ENVELOPE, seal},
    request,
    rooms::Rooms,
    text::{REFUSED_IN_DISPLAY_NAMES, check_display_name, check_name},
};
use common::*;
use data_encoding::BASE64;
use serde_json::{Value, json};

/// Signs without any check.
fn forge(kind: &str, payload: &Value, key: u8) -> Envelope {
    seal(kind, payload.to_string().as_bytes(), &common::key(key))
}

fn registry() -> Registry {
    let short = ShortName {
        id: id(3),
        room: id(ROOM),
    };
    Registry {
        version: 4,
        creators: vec![id(1)],
        banned: vec![id(9)],
        names: [("mygame".to_string(), short)].into(),
    }
}

fn full_members() -> Members {
    let mut m = members(7, &[1, 2, 3]);
    m.members[2].only = Some(vec![id(1)]);
    m.members[2].machine = true;
    m.members[1].name = "Ștefan 🎮".into();
    m.removed = vec![id(8)];
    m.closed_invites = vec![id(0x21)];
    m.names = [("minecraft".to_string(), NameEntry { id: id(3) })].into();
    m
}

fn valid() -> Vec<(&'static str, Envelope)> {
    let mut rules = rules(3);
    rules.relays = vec![
        "http://relay.example:3340".into(),
        "https://relay2.example/".into(),
    ];
    vec![
        ("registry", sign(registry(), ALAN)),
        ("room", sign(room_doc(1), ROOM)),
        ("rules", sign(rules, ROOM)),
        ("members signed by the room key", sign(full_members(), ROOM)),
        ("members signed by an admin", sign(full_members(), 2)),
        ("invite", sign(invite(INVITE), ROOM)),
        ("join", sign(join(INVITE, 4), INVITE)),
        (
            "spaces and order in the payload are free, the signed bytes count",
            seal(
                "room",
                format!(
                    "{{ \"version\": 1,\n \"created_by\": \"{}\", \"room\": \"{}\" }}",
                    id(1),
                    id(ROOM)
                )
                .as_bytes(),
                &key(ROOM),
            ),
        ),
    ]
}

/// Adds L, the order of the group, to S: the same signature in a form that must be refused.
fn with_order_added(sig: &str) -> String {
    let mut bytes = data_encoding::HEXLOWER.decode(sig.as_bytes()).unwrap();
    let order = "edd3f55c1a631258d69cf7a2def9de1400000000000000000000000000000010";
    let order = data_encoding::HEXLOWER.decode(order.as_bytes()).unwrap();
    let mut carry = 0;
    for (s, l) in bytes[32..].iter_mut().zip(order) {
        let sum = u16::from(*s) + u16::from(l) + carry;
        *s = sum as u8;
        carry = sum >> 8;
    }
    data_encoding::HEXLOWER.encode(&bytes)
}

fn refused() -> Vec<(&'static str, Refused, String)> {
    let mut list = Vec::new();
    let good = sign(room_doc(1), ROOM);
    let mut raw = |name, why, envelope: String| list.push((name, why, envelope));

    // The envelope.
    raw("not JSON", Refused::BadEnvelope, "{".into());
    raw("not an object", Refused::BadEnvelope, "[]".into());
    let fields = [&good.kind, &good.payload, &good.by, &good.sig];
    raw(
        "an array of the fields",
        Refused::BadEnvelope,
        json!(fields).to_string(),
    );
    let with = |field: &str, value: Value| {
        let mut e = serde_json::to_value(&good).unwrap();
        e[field] = value;
        e.to_string()
    };
    raw("an unknown field", Refused::BadEnvelope, with("extra", json!(1)));
    raw(
        "a field twice",
        Refused::BadEnvelope,
        good.to_json().replacen('{', "{\"type\":\"room\",", 1),
    );
    raw(
        "an unknown type",
        Refused::UnknownType,
        with("type", json!("chat")),
    );
    raw(
        "a type with other letters",
        Refused::UnknownType,
        with("type", json!("Room")),
    );
    raw(
        "upper-case hex digits in the key",
        Refused::BadEnvelope,
        with("by", json!(good.by.to_uppercase())),
    );
    raw(
        "upper-case hex digits in the signature",
        Refused::BadEnvelope,
        with("sig", json!(good.sig.to_uppercase())),
    );
    raw(
        "a short signature",
        Refused::BadEnvelope,
        with("sig", json!(good.sig[2..])),
    );
    let url_safe = seal("room", "{\"room\":\"~~~???>>>\"}".as_bytes(), &key(ROOM));
    let mut e = serde_json::to_value(&url_safe).unwrap();
    e["payload"] = json!(url_safe.payload.replace('+', "-").replace('/', "_"));
    assert_ne!(e["payload"], json!(url_safe.payload));
    raw("base64 in the form for URLs", Refused::BadEnvelope, e.to_string());
    let padded = seal("room", b"{}", &key(ROOM));
    assert_eq!(padded.payload, "e30=");
    let mut e = serde_json::to_value(&padded).unwrap();
    e["payload"] = json!("e30");
    raw("base64 without padding", Refused::BadEnvelope, e.to_string());
    e["payload"] = json!("e31=");
    raw("base64 with leftover bits", Refused::BadEnvelope, e.to_string());

    // The signature.
    let mut altered = room_doc(1);
    altered.created_by = id(3);
    raw(
        "an altered payload",
        Refused::BadSignature,
        with("payload", json!(sign(altered, ROOM).payload)),
    );
    raw(
        "somebody else's key",
        Refused::BadSignature,
        with("by", json!(id(3).to_string())),
    );
    let as_other = forge("join", &serde_json::to_value(join(INVITE, 4)).unwrap(), INVITE);
    raw(
        "a signature made for another type",
        Refused::BadSignature,
        Envelope {
            kind: "invite".into(),
            ..as_other
        }
        .to_json(),
    );
    raw(
        "S of the signature not reduced",
        Refused::BadSignature,
        with("sig", json!(with_order_added(&good.sig))),
    );
    // With the identity as key and R, and S = 0, a lenient check accepts any message.
    let identity = format!("01{}", "00".repeat(31));
    raw(
        "a key of small order",
        Refused::BadSignature,
        Envelope {
            by: identity.clone(),
            sig: format!("{identity}{}", "00".repeat(32)),
            ..good.clone()
        }
        .to_json(),
    );
    let not_canonical = format!("ee{}7f", "ff".repeat(30));
    raw(
        "the same key in a form that is not canonical",
        Refused::BadSignature,
        Envelope {
            by: not_canonical,
            sig: format!("{identity}{}", "00".repeat(32)),
            ..good.clone()
        }
        .to_json(),
    );

    // The payload. Each is a good document with one change.
    let mut bad = |name, why, kind: &str, payload: Value, key: u8| {
        list.push((name, why, forge(kind, &payload, key).to_json()));
    };
    let edit = |base: Value, path: &str, value: Value| {
        let mut base = base;
        let (parent, field) = path.rsplit_once('/').unwrap();
        base.pointer_mut(parent).unwrap()[field] = value;
        base
    };
    let room = serde_json::to_value(room_doc(1)).unwrap();
    let rules_ = serde_json::to_value(rules(1)).unwrap();
    let list_ = serde_json::to_value(full_members()).unwrap();
    let invite_ = serde_json::to_value(invite(INVITE)).unwrap();
    let join_ = serde_json::to_value(join(INVITE, 4)).unwrap();
    let registry_ = serde_json::to_value(registry()).unwrap();
    let hex = |n: u8| json!(id(n).to_string());

    let p = Refused::BadPayload;
    bad(
        "payload with an unknown field",
        p,
        "room",
        edit(room.clone(), "/extra", json!(1)),
        ROOM,
    );
    let mut missing = room.clone();
    missing.as_object_mut().unwrap().remove("version");
    bad("payload without a field", p, "room", missing, ROOM);
    bad(
        "a version as text",
        p,
        "room",
        edit(room.clone(), "/version", json!("1")),
        ROOM,
    );
    bad(
        "a negative version",
        p,
        "room",
        edit(room.clone(), "/version", json!(-1)),
        ROOM,
    );
    let v_ = Refused::BadVersion;
    bad(
        "version 0",
        v_,
        "room",
        edit(room.clone(), "/version", json!(0)),
        ROOM,
    );
    bad(
        "version 2^53",
        v_,
        "room",
        edit(room.clone(), "/version", json!(1u64 << 53)),
        ROOM,
    );
    bad(
        "a room document signed by another key",
        Refused::WrongSigner,
        "room",
        room.clone(),
        1,
    );
    bad(
        "a short id",
        p,
        "room",
        edit(room.clone(), "/created_by", json!("ab")),
        ROOM,
    );
    bad(
        "an id with upper-case hex digits",
        p,
        "room",
        edit(
            room.clone(),
            "/created_by",
            json!(id(1).to_string().to_uppercase()),
        ),
        ROOM,
    );

    bad(
        "rules signed by an admin",
        Refused::WrongSigner,
        "rules",
        rules_.clone(),
        2,
    );
    for (name, value) in [
        ("an empty room name", ""),
        ("a room name with upper-case letters", "Treehouse"),
        ("a room name that starts with -", "-tree"),
        ("a room name that ends with -", "tree-"),
        ("a room name with a dot", "tree.house"),
        (
            "a room name of 33 characters",
            "a23456789012345678901234567890123",
        ),
    ] {
        bad(
            name,
            Refused::BadName,
            "rules",
            edit(rules_.clone(), "/name", json!(value)),
            ROOM,
        );
    }
    bad(
        "members may remove",
        Refused::BadRight,
        "rules",
        edit(rules_.clone(), "/remove", json!("members")),
        ROOM,
    );
    bad(
        "members may name",
        Refused::BadRight,
        "rules",
        edit(rules_.clone(), "/names_by", json!("members")),
        ROOM,
    );
    bad(
        "an unknown right",
        p,
        "rules",
        edit(rules_.clone(), "/invite", json!("all")),
        ROOM,
    );
    let twice = json!([hex(2), hex(2)]);
    bad(
        "an admin twice",
        Refused::Duplicate,
        "rules",
        edit(rules_.clone(), "/admins", twice),
        ROOM,
    );
    bad(
        "a relay with another scheme",
        Refused::BadRelay,
        "rules",
        edit(rules_.clone(), "/relays", json!(["ftp://relay.example"])),
        ROOM,
    );
    let five: Vec<_> = (0..5).map(|n| format!("http://r{n}.example")).collect();
    bad(
        "five relays",
        Refused::Limit,
        "rules",
        edit(rules_.clone(), "/relays", json!(five)),
        ROOM,
    );

    let m = "members";
    for (name, value) in [
        ("an address outside", "10.214.77.3"),
        ("a public address", "8.8.8.8"),
        ("the address of the name server", "10.213.0.53"),
        ("an address in x.x.255.x", "10.213.255.3"),
        ("an address that ends with 0", "10.213.77.0"),
        ("an address that ends with 255", "10.213.77.255"),
    ] {
        let payload = edit(list_.clone(), "/members/2/ip", json!(value));
        bad(name, Refused::BadAddress, m, payload, ROOM);
    }
    let zeros = edit(list_.clone(), "/members/2/ip", json!("10.213.077.3"));
    bad("an address with a leading zero", p, m, zeros, ROOM);
    for (name, value) in [
        ("an empty display name", ""),
        ("a display name with a line break", "a\nb"),
        ("a display name that turns the text direction", "a\u{202e}b"),
        ("a display name with an invisible character", "vlad\u{200b}"),
        ("a display name with a space at the end", "vlad "),
        (
            "a display name of 33 characters",
            "ăăăăăăăăăăăăăăăăăăăăăăăăăăăăăăăăă",
        ),
    ] {
        let payload = edit(list_.clone(), "/members/2/name", json!(value));
        bad(name, Refused::BadDisplayName, m, payload, ROOM);
    }
    bad(
        "a member twice",
        Refused::Duplicate,
        m,
        edit(list_.clone(), "/members/0/id", hex(2)),
        ROOM,
    );
    bad(
        "an address twice",
        Refused::Duplicate,
        m,
        edit(list_.clone(), "/members/0/ip", json!("10.213.77.2")),
        ROOM,
    );
    bad(
        "a member who is also removed",
        Refused::Contradiction,
        m,
        edit(list_.clone(), "/removed", json!([hex(2)])),
        ROOM,
    );
    bad(
        "`only` with somebody who is not a member",
        Refused::NotAMember,
        m,
        edit(list_.clone(), "/members/2/only", json!([hex(5)])),
        ROOM,
    );
    bad(
        "`only` with the member itself",
        Refused::NotAMember,
        m,
        edit(list_.clone(), "/members/2/only", json!([hex(3)])),
        ROOM,
    );
    bad(
        "`only` is null",
        p,
        m,
        edit(list_.clone(), "/members/2/only", json!(null)),
        ROOM,
    );
    bad(
        "`machine` is not a yes or no",
        p,
        m,
        edit(list_.clone(), "/members/2/machine", json!(1)),
        ROOM,
    );
    bad(
        "a name for somebody who is not a member",
        Refused::NotAMember,
        m,
        edit(list_.clone(), "/names/minecraft", json!({"id": hex(5)})),
        ROOM,
    );
    bad(
        "a bad name of an entry",
        Refused::BadName,
        m,
        edit(list_.clone(), "/names/a_b", json!({"id": hex(3)})),
        ROOM,
    );
    let many: Vec<_> = (0..251u32)
        .map(|n| json!({"id": format!("{n:064x}"), "name": "m", "ip": format!("10.213.{}.{}", 1 + n / 200, 1 + n % 200), "ip_sig": "00".repeat(64)}))
        .collect();
    let mut crowd = serde_json::to_value(members(1, &[])).unwrap();
    crowd["members"] = json!(many);
    bad("251 members", Refused::Limit, m, crowd, ROOM);

    bad(
        "a join signed by the device",
        Refused::WrongSigner,
        "join",
        join_.clone(),
        4,
    );
    let sig = Refused::BadSignature;
    let change = |field: &str, value| edit(join_.clone(), field, value);
    let elsewhere = change("/ip", json!("10.213.77.40"));
    bad(
        "a join with the signature of the device for another address",
        sig,
        "join",
        elsewhere,
        INVITE,
    );
    bad(
        "a join for another device than the one that signed",
        sig,
        "join",
        change("/id", hex(3)),
        INVITE,
    );
    bad(
        "a join for another room than the device signed",
        sig,
        "join",
        change("/room", hex(0x11)),
        INVITE,
    );
    let short = change("/device_sig", json!("ab"));
    bad(
        "a join with a short signature of the device",
        p,
        "join",
        short,
        INVITE,
    );
    let mut unsigned = join_.clone();
    unsigned.as_object_mut().unwrap().remove("device_sig");
    bad(
        "a join without the signature of the device",
        p,
        "join",
        unsigned,
        INVITE,
    );
    let mut unproven = join_.clone();
    unproven.as_object_mut().unwrap().remove("ip_sig");
    bad("a join without `ip_sig`", p, "join", unproven, INVITE);
    let short = change("/ip_sig", json!("ab"));
    bad("a join with a short `ip_sig`", p, "join", short, INVITE);
    let mut unproven = list_.clone();
    unproven["members"][2].as_object_mut().unwrap().remove("ip_sig");
    bad("a member without `ip_sig`", p, m, unproven, ROOM);
    let mut unruled = list_.clone();
    unruled.as_object_mut().unwrap().remove("rules");
    bad("a list without the version of the rules", p, m, unruled, ROOM);
    bad(
        "a list under rules 0",
        v_,
        m,
        edit(list_.clone(), "/rules", json!(0)),
        ROOM,
    );
    bad(
        "a join with a bad address",
        Refused::BadAddress,
        "join",
        edit(join_, "/ip", json!("127.0.0.1")),
        INVITE,
    );
    bad(
        "an invite with a label of two lines",
        Refused::BadDisplayName,
        "invite",
        edit(invite_, "/label", json!("a\nb")),
        ROOM,
    );
    bad(
        "a registry with a bad short name",
        Refused::BadName,
        "registry",
        edit(
            registry_,
            "/names/MyGame",
            json!({"id": hex(3), "room": hex(ROOM)}),
        ),
        ALAN,
    );

    let text = serde_json::to_string(&full_members()).unwrap();
    let twice = text.replace(
        "\"names\":{",
        &format!("\"names\":{{\"minecraft\":{{\"id\":\"{}\"}},", id(1)),
    );
    list.push((
        "the same name twice in an object",
        Refused::BadPayload,
        seal(m, twice.as_bytes(), &key(ROOM)).to_json(),
    ));
    list
}

/// Documents that are accepted one after the other, and one more with its result, on the creator's device.
fn sequences() -> Vec<Value> {
    let start = |rules: Rules| {
        let list = members(5, &[1, 2, 3]);
        vec![sign(room_doc(1), ROOM), sign(rules, ROOM), sign(list, ROOM)]
    };
    let usual = || start(rules(1));
    let list = |version, who: &[u8]| members(version, who);
    let removed = |version, who: &[u8], gone: u8| {
        let mut m = members(version, who);
        m.removed = vec![id(gone)];
        m
    };
    let and = |mut docs: Vec<Envelope>, more: Vec<Envelope>| {
        docs.extend(more);
        docs
    };
    let owner_only = || {
        let mut r = rules(1);
        (r.invite, r.remove, r.names_by) = (Who::Owner, Who::Owner, Who::Owner);
        start(r)
    };
    let under = |version, rules| {
        let mut m = members(version, &[1, 2, 3]);
        m.rules = rules;
        m
    };
    let members_invite = || {
        let mut r = rules(1);
        r.invite = Who::Members;
        start(r)
    };
    let three_days = |more| {
        let mut i = invite(INVITE);
        i.expires = NOW + 3 * DAY + more;
        i
    };
    let mut demoted = rules(2);
    demoted.admins = vec![];
    let mut named = list(6, &[1, 2, 3]);
    named.names = [("game".to_string(), NameEntry { id: id(3) })].into();
    let mut moved = list(6, &[1, 2, 3]);
    moved.members[2].ip = ip(4).into();
    let mut muted = list(6, &[1, 2, 3]);
    muted.members[0].only = Some(vec![]);
    let mut closed = list(6, &[1, 2, 3]);
    closed.closed_invites = vec![id(INVITE)];
    let mut far = list(6, &[1, 2, 3]);
    far.expires = NOW + 32 * DAY;
    let mut dead = list(6, &[1, 2, 3]);
    dead.expires = NOW;
    let mut far_invite = invite(INVITE);
    far_invite.expires = NOW + 32 * DAY;
    let mut old_invite = invite(INVITE);
    old_invite.expires = NOW;
    let mut admin_moved = list(6, &[1, 2, 3, 4]);
    admin_moved.members[3].ip = ip(40).into();
    let with_proof = |address: Address| {
        let mut m = list(6, &[1, 2, 3, 4]);
        m.members[3].ip_sig = address.ip_sig;
        m
    };
    let join_with = |address: Address| {
        let join = Join::new(id(ROOM), id(INVITE), &key(4), "m4", &address);
        sign(join, INVITE)
    };
    let by_alan = || Address::sign(&key(ALAN), &id(4), ip(4).into());
    let of_other = || Address {
        ip_sig: address(5).ip_sig,
        ..address(4)
    };
    let elsewhere = || Address {
        ip: ip(40).into(),
        ..address(4)
    };
    let unproven = Err(Refused::AddressNotProven);
    let invited = || and(usual(), vec![sign(invite(INVITE), 2)]);

    type Case = (&'static str, Vec<Envelope>, Envelope, Result<(), Refused>);
    let cases: Vec<Case> = vec![
        (
            "the next list by an admin",
            usual(),
            sign(list(6, &[1, 2, 3, 4]), 2),
            Ok(()),
        ),
        (
            "the same list again",
            usual(),
            sign(list(5, &[1, 2, 3]), ROOM),
            Ok(()),
        ),
        (
            "an older list",
            usual(),
            sign(list(4, &[1, 2, 3]), ROOM),
            Err(Refused::Older),
        ),
        (
            "another list of the same version",
            usual(),
            sign(list(5, &[1, 2]), ROOM),
            Err(Refused::Conflict),
        ),
        (
            "older rules",
            and(usual(), vec![sign(rules(3), ROOM)]),
            sign(rules(2), ROOM),
            Err(Refused::Older),
        ),
        (
            "a version above the time",
            usual(),
            sign(list(NOW + 1, &[1, 2, 3]), ROOM),
            Err(Refused::FutureVersion),
        ),
        (
            "a list by a member",
            usual(),
            sign(list(6, &[1, 2, 3]), 3),
            Err(Refused::NotAllowed),
        ),
        (
            "a list by a stranger",
            usual(),
            sign(list(6, &[1, 2, 3, 5]), 5),
            Err(Refused::NotAllowed),
        ),
        (
            "a list valid for too long",
            usual(),
            sign(far, ROOM),
            Err(Refused::TooFarAhead),
        ),
        (
            "an expired list is accepted, and the room is dead",
            usual(),
            sign(dead, ROOM),
            Ok(()),
        ),
        (
            "an admin who is no longer one",
            and(usual(), vec![sign(demoted, ROOM)]),
            sign(list(6, &[1, 2, 3]), 2),
            Err(Refused::NotAllowed),
        ),
        (
            "a removed admin puts themselves back",
            and(usual(), vec![sign(removed(6, &[1, 3], 2), ROOM)]),
            sign(list(7, &[1, 2, 3]), 2),
            Err(Refused::NotAllowed),
        ),
        (
            "a removed admin comes back with an old list",
            and(usual(), vec![sign(removed(6, &[1, 3], 2), ROOM)]),
            sign(list(5, &[1, 2, 3]), ROOM),
            Err(Refused::Older),
        ),
        (
            "an admin removes a member",
            usual(),
            sign(removed(6, &[1, 2], 3), 2),
            Ok(()),
        ),
        (
            "an admin removes the creator",
            usual(),
            sign(removed(6, &[2, 3], 1), 2),
            Err(Refused::Protected),
        ),
        (
            "an admin leaves the creator out",
            usual(),
            sign(list(6, &[2, 3]), 2),
            Err(Refused::Protected),
        ),
        (
            "an admin changes an address",
            usual(),
            sign(moved, 2),
            Err(Refused::NotAllowed),
        ),
        (
            "an admin isolates the creator",
            usual(),
            sign(muted, 2),
            Err(Refused::NotAllowed),
        ),
        (
            "an admin removes, but only the owner may",
            owner_only(),
            sign(removed(6, &[1, 2], 3), 2),
            Err(Refused::NotAllowed),
        ),
        (
            "an admin names, but only the owner may",
            owner_only(),
            sign(named, 2),
            Err(Refused::NotAllowed),
        ),
        (
            "an admin renews where only the owner may remove",
            owner_only(),
            sign(list(6, &[1, 2, 3]), 2),
            Ok(()),
        ),
        ("an invite by an admin", usual(), sign(invite(INVITE), 2), Ok(())),
        (
            "an invite by a member",
            usual(),
            sign(invite(INVITE), 3),
            Err(Refused::NotAllowed),
        ),
        (
            "an invite by an admin, but only the owner may",
            owner_only(),
            sign(invite(INVITE), 2),
            Err(Refused::NotAllowed),
        ),
        (
            "an invite by a member who may, for 72 hours",
            members_invite(),
            sign(three_days(0), 3),
            Ok(()),
        ),
        (
            "an invite by a member who may, for longer",
            members_invite(),
            sign(three_days(1), 3),
            Err(Refused::TooFarAhead),
        ),
        (
            "an invite by an admin for longer than 72 hours",
            members_invite(),
            sign(three_days(1), 2),
            Ok(()),
        ),
        (
            "a list under rules that are not known yet",
            usual(),
            sign(under(6, 2), ROOM),
            Err(Refused::WaitsForRules),
        ),
        (
            "a list under new rules",
            and(usual(), vec![sign(rules(2), ROOM)]),
            sign(under(6, 2), 2),
            Ok(()),
        ),
        (
            "a list under older rules than the current rules, but not than the current list",
            and(usual(), vec![sign(rules(2), ROOM)]),
            sign(under(6, 1), 2),
            Ok(()),
        ),
        (
            "a list under older rules than the current list",
            and(usual(), vec![sign(rules(2), ROOM), sign(under(6, 2), ROOM)]),
            sign(under(7, 1), 2),
            Err(Refused::OlderRules),
        ),
        (
            "an expired invite",
            usual(),
            sign(old_invite, ROOM),
            Err(Refused::Expired),
        ),
        (
            "an invite valid for too long",
            usual(),
            sign(far_invite, ROOM),
            Err(Refused::TooFarAhead),
        ),
        (
            "a closed invite",
            and(usual(), vec![sign(closed.clone(), 2)]),
            sign(invite(INVITE), ROOM),
            Err(Refused::Closed),
        ),
        ("a join", invited(), sign(join(INVITE, 4), INVITE), Ok(())),
        (
            "a join without the invite",
            usual(),
            sign(join(INVITE, 4), INVITE),
            Err(Refused::MissingInvite),
        ),
        (
            "a second join with one invite",
            and(invited(), vec![sign(join(INVITE, 4), INVITE)]),
            sign(join(INVITE, 5), INVITE),
            Err(Refused::Used),
        ),
        (
            "a join with a closed invite",
            and(invited(), vec![sign(closed, 2)]),
            sign(join(INVITE, 4), INVITE),
            Err(Refused::Closed),
        ),
        (
            "a removed device joins again",
            and(
                usual(),
                vec![sign(removed(6, &[1, 2, 3], 4), 2), sign(invite(INVITE), 2)],
            ),
            sign(join(INVITE, 4), INVITE),
            Err(Refused::Removed),
        ),
        (
            "a banned device joins",
            and(invited(), vec![sign(registry(), ALAN)]),
            sign(join(INVITE, 9), INVITE),
            Err(Refused::Banned),
        ),
        (
            "a list that skips a version, by the room key",
            usual(),
            sign(list(7, &[1, 2, 3]), ROOM),
            Ok(()),
        ),
        (
            "a list that skips a version, by an admin",
            usual(),
            sign(list(7, &[1, 2, 3]), 2),
            Ok(()),
        ),
        (
            "a list with an address that was given to another device",
            usual(),
            sign(with_proof(of_other()), 2),
            unproven,
        ),
        (
            "a list with another address than was given",
            usual(),
            sign(admin_moved, ROOM),
            unproven,
        ),
        (
            "a list with an address signed by the Alan key",
            usual(),
            sign(with_proof(by_alan()), ROOM),
            unproven,
        ),
        (
            "a join with an address that was given to another device",
            invited(),
            join_with(of_other()),
            unproven,
        ),
        (
            "a join with another address than was given",
            invited(),
            join_with(elsewhere()),
            unproven,
        ),
        (
            "a join with an address signed by the Alan key",
            invited(),
            join_with(by_alan()),
            unproven,
        ),
        (
            "a member joins again with another invite",
            invited(),
            sign(join(INVITE, 3), INVITE),
            Err(Refused::AlreadyIn),
        ),
        (
            "a registry by somebody else",
            usual(),
            sign(registry(), ROOM),
            Err(Refused::WrongSigner),
        ),
        (
            "an older registry",
            vec![sign(registry(), ALAN)],
            {
                let mut r = registry();
                r.version = 3;
                r.banned = vec![];
                sign(r, ALAN)
            },
            Err(Refused::Older),
        ),
    ];
    let run = |(name, before, then, expected): Case| {
        let mut rooms = Rooms::new(keys(), id(1), address(1)).unwrap();
        rooms.add_room(id(ROOM)).unwrap();
        for doc in &before {
            rooms.accept(doc, NOW).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        let unchanged = rooms.clone();
        // A held list does not count yet, and only the list itself is remembered.
        let result = rooms.accept(&then, NOW).map(|change| change.held);
        let held = result == Ok(true);
        let result = result.map(|_| ());
        assert_eq!(result, expected, "{name}");
        if expected.is_err() {
            assert_eq!(rooms, unchanged, "{name}");
        }
        let reason = match held {
            true => Some("held"),
            false => expected.err().map(Refused::code),
        };
        json!({"name": name, "before": before, "then": then, "ok": reason.is_none(), "reason": reason})
    };
    cases.into_iter().map(run).collect()
}

/// Who may use which address. In a member list and in a join, each `ip_sig` must be good.
fn address_proofs() -> Vec<Value> {
    let good = address(4);
    let by_alan = Address::sign(&key(ALAN), &id(4), good.ip);
    let elsewhere: std::net::Ipv4Addr = ip(5).into();
    [
        ("valid", 4, good.ip, &good, true),
        ("of another device", 5, good.ip, &good, false),
        ("of another address", 4, elsewhere, &good, false),
        ("signed by the Alan key", 4, good.ip, &by_alan, false),
    ]
    .map(|(name, device, ip, signed, ok)| {
        let shown = Address {
            ip,
            ip_sig: signed.ip_sig.clone(),
        };
        assert_eq!(shown.check(&id(ADDRESS), &id(device)).is_ok(), ok, "{name}");
        json!({"name": name, "device": id(device), "ip": ip, "ip_sig": shown.ip_sig, "ok": ok})
    })
    .into()
}

fn registration_proofs() -> Vec<Value> {
    let proof = request::registration_proof(&key(INVITE), &id(4));
    [
        ("valid", INVITE, 4, true),
        ("another device", INVITE, 5, false),
        ("another invite", 0x21, 4, false),
    ]
    .map(|(name, invite, device, ok)| {
        let (invite, device) = (id(invite), id(device));
        let result = request::check_registration_proof(&invite, &device, &proof);
        assert_eq!(result.is_ok(), ok, "{name}");
        json!({"name": name, "invite": invite, "device": device, "proof": proof, "ok": ok})
    })
    .into()
}

fn secret(name: &str, key: &Secret) -> Value {
    let bytes = data_encoding::HEXLOWER.encode(&key.to_bytes());
    json!({"name": name, "secret": bytes, "id": key.id()})
}

fn generate() -> Value {
    let valid: Vec<_> = valid()
        .into_iter()
        .map(|(name, envelope)| {
            envelope.open().unwrap_or_else(|e| panic!("{name}: {e}"));
            let payload = BASE64.decode(envelope.payload.as_bytes()).unwrap();
            let payload: Value = serde_json::from_slice(&payload).unwrap();
            json!({"name": name, "envelope": envelope, "payload": payload})
        })
        .collect();
    let refused: Vec<_> = refused()
        .into_iter()
        .map(|(name, why, text)| {
            let result = Envelope::parse(text.as_bytes()).and_then(|e| e.open());
            assert_eq!(result.err(), Some(why), "{name}");
            json!({"name": name, "reason": why.code(), "envelope_text": text})
        })
        .collect();

    let nonce = [0xab; 16];
    let body = br#"{"hello":"alan"}"#;
    let headers = request::sign(&key(1), "POST", "/v1/rooms?x=1", NOW, &nonce, body);
    let code = InviteCode {
        room: id(ROOM),
        key: key(INVITE),
    };
    let display_names = [
        "Vlad",
        "V",
        "Ana Maria",
        "Ștefan 🎮",
        "山田",
        "",
        " a",
        "a ",
        "a  b",
        "a\tb",
        "a\u{0}",
        "a\u{ad}b",
        "a\u{202e}b",
        "a\u{2066}b",
        "a\u{200d}b",
        "\u{3164}",
        "a\u{a0}b",
        "a\u{fe0f}",
        "a\u{e0041}",
        "12345678901234567890123456789012",
        "123456789012345678901234567890123",
        "🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮🎮",
    ];
    let names = ["a", "a-b", "7", "", "-a", "a-", "A", "a.b", "a_b", "é"];
    let addresses = [
        "10.213.1.1",
        "10.213.254.254",
        "10.213.0.53",
        "10.213.0.1",
        "10.213.255.1",
        "10.213.1.0",
        "10.213.1.255",
        "10.212.1.1",
        "192.168.1.1",
    ];
    let relays = [
        "http://home.example:3340",
        "https://home.example",
        "https://home.example/",
        "http://1.2.3.4:80",
        "HTTP://home.example",
        "http://",
        "http://home.example/relay",
        "http://user@home.example",
        "http://home.example:0",
        "http://home.example:65536",
        "http://home.example:",
        "http://[::1]",
        "http://home.example?x",
        "http://home.example#x",
        "http://-home.example",
        "http://home.example:+80",
        "ws://home.example",
    ];
    let ranges: Vec<_> = REFUSED_IN_DISPLAY_NAMES
        .iter()
        .map(|r| [*r.start(), *r.end()])
        .collect();

    json!({
        "about": "Generated by crates/core/tests/vectors.rs. The keys are for tests only. `valid` and `refused` \
            concern one document alone, without the time or a room's state. Several faults may be found in any order, \
            so compare `reason` only as far as it is useful; every one of `refused` must be refused. In \
            `sequences`, the documents of `before` are accepted at the time `now`, and then the one in `then` is or \
            is not. They are for a device. It puts an admin's list that skips versions aside (`held`), where the Worker \
            answers with a conflict.",
        "now": NOW,
        "max_envelope_bytes": MAX_ENVELOPE,
        "keys": [
            secret("creator's device", &key(1)), secret("admin", &key(2)), secret("member", &key(3)),
            secret("newcomer", &key(4)), secret("stranger", &key(5)), secret("removed", &key(8)),
            secret("banned", &key(9)), secret("room", &key(ROOM)), secret("invite", &key(INVITE)),
            secret("closed invite", &key(0x21)), secret("alan", &key(ALAN)),
            secret("address", &key(ADDRESS)),
        ],
        "valid": valid,
        "refused": refused,
        "sequences": sequences(),
        "names": names.map(|n| json!({"text": n, "ok": check_name(n).is_ok()})),
        "display_names": display_names.map(|n| json!({"text": n, "ok": check_display_name(n).is_ok()})),
        "display_name_refused_ranges": ranges,
        "addresses": addresses.map(|a| json!({"text": a, "ok": check_address(a.parse().unwrap()).is_ok()})),
        "relays": relays.map(|r| json!({"text": r, "ok": check_relay(r).is_ok()})),
        "request": {
            "method": "POST", "path": "/v1/rooms?x=1", "body": String::from_utf8_lossy(body),
            "headers": headers.into_iter().collect::<std::collections::BTreeMap<_, _>>(),
        },
        "registration_proofs": registration_proofs(),
        "address_proofs": address_proofs(),
        "codes": {
            "invite": code.encode(), "link": code.link("alan.example"),
            "room": id(ROOM), "invite_id": id(INVITE), "backup_of_room_key": encode_backup(&key(ROOM)),
        },
        "rights": [Who::Owner, Who::Admins, Who::Members],
    })
}

#[test]
fn the_file_is_up_to_date() {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/vectors.json");
    let text = serde_json::to_string_pretty(&generate()).unwrap() + "\n";
    if std::env::var_os("ALAN_WRITE_VECTORS").is_some() {
        std::fs::write(file, text).unwrap();
        return;
    }
    let current = std::fs::read_to_string(file).unwrap().replace("\r\n", "\n");
    assert!(current == text, "run this test once with ALAN_WRITE_VECTORS=1");
}
