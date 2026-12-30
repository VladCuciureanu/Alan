//! Generates `tests/vectors.json`, which other implementations check themselves against.
//!
//! Writes the file when `ALAN_WRITE_VECTORS` is set, and otherwise checks that it is up to date.

mod common;

use alan_core::{
    Id, Refused, Secret,
    addresses::address,
    code::{Code, InviteCode, PassCode},
    desk::{
        check_address, hello, new_owner_proof, open_hash, owner_proof, pass_proof, restore_proof, setup_proof,
    },
    documents::{FORMAT, Members, More, Pass, Registry, Rules, Who, check_relay},
    envelope::{Envelope, MAX_ENVELOPE, seal},
    request,
    rooms::Rooms,
    sealed::Kind,
    text::{REFUSED_IN_DISPLAY_NAMES, check_display_name, check_name},
    words::words,
};
use common::*;
use data_encoding::BASE64;
use serde_json::{Value, json};

/// Signs without any check.
fn forge(kind: &str, payload: &Value, key: u8) -> Envelope {
    seal(kind, payload.to_string().as_bytes(), &common::key(key))
}

fn registry() -> Registry {
    Registry {
        format: FORMAT,
        version: 4,
        owners: vec![id(1)],
        creators: vec![id(1), id(2)],
        no_creators: vec![id(3)],
        banned: vec![id(9)],
        invites_let_in: None,
        more: More::new(),
    }
}

fn pass() -> Pass {
    Pass {
        format: FORMAT,
        pass: id(PASS),
        uses: 5,
        expires: NOW + 7 * DAY,
        create: true,
        more: More::new(),
    }
}

fn full_members() -> Members {
    let mut m = members(7, &[1, 2, 3]);
    m.members[1] = member_named(id(2), "\u{218}tefan \u{1f3ae}");
    m.members[2].only = Some(vec![id(1)]);
    m.members[2].machine = true;
    m.removed = vec![id(8)];
    m.closed_invites = vec![id(0x21)];
    m.sites = sites(6, &[site("minecraft", 3)]);
    with_secret(m, 1)
}

/// So many lists in each other.
fn nested(depth: usize) -> Value {
    (1..depth).fold(json!([]), |inner, _| json!([inner]))
}

fn valid() -> Vec<(&'static str, Envelope)> {
    let mut later = full_members();
    later
        .more
        .insert("colour".into(), json!({"a": [1, null, true, "x"]}));
    later.members[0].more.insert("person".into(), json!("somebody"));
    vec![
        ("registry", sign(registry(), OWNER)),
        (
            "registry under which invites let nobody in",
            sign(
                Registry {
                    invites_let_in: Some(false),
                    ..registry()
                },
                OWNER,
            ),
        ),
        ("pass", sign(pass(), OWNER)),
        ("room", sign(room_doc(1), ROOM)),
        ("rules", sign(rules(3), ROOM)),
        ("members signed by the room key", sign(full_members(), ROOM)),
        ("members signed by an admin", sign(full_members(), 2)),
        ("members with what a later Alan has added", sign(later, 2)),
        ("invite", sign(invite(INVITE), ROOM)),
        ("join", sign(join(INVITE, 4), INVITE)),
        (
            "spaces and order in the payload are free, the signed bytes count",
            seal(
                "room",
                format!(
                    "{{ \"version\": 1,\n \"created_by\": \"{}\", \"room\": \"{}\", \"format\": 3 }}",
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
        match base.pointer_mut(parent).unwrap() {
            Value::Array(all) => all[field.parse::<usize>().unwrap()] = value,
            object => object[field] = value,
        }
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
    for (name, field) in [
        ("an owner twice", "owners"),
        ("a creator twice", "creators"),
        ("somebody twice who may not create rooms", "no_creators"),
        ("a banned device twice", "banned"),
    ] {
        let twice = edit(registry_.clone(), &format!("/{field}"), json!([hex(1), hex(1)]));
        bad(name, Refused::Duplicate, "registry", twice, OWNER);
    }
    let mut none = registry_.clone();
    none.as_object_mut().unwrap().remove("owners");
    bad("a registry without owners", p, "registry", none, OWNER);
    let word = edit(registry_, "/invites_let_in", json!("no"));
    bad("a word for whether invites let in", p, "registry", word, OWNER);
    let pass_ = serde_json::to_value(pass()).unwrap();
    for (name, why, path, value) in [
        ("a pass for nobody", Refused::Limit, "/uses", json!(0)),
        ("a pass for too many", Refused::Limit, "/uses", json!(51)),
        ("a pass without its key", p, "/pass", json!("")),
        ("a pass with a number for a right", p, "/create", json!(1)),
        ("a pass without an end", p, "/expires", json!(null)),
    ] {
        bad(name, why, "pass", edit(pass_.clone(), path, value), OWNER);
    }
    for (name, value) in [
        ("a fraction", json!(1.5)),
        ("a negative number", json!(-1)),
        ("2^53", json!(1u64 << 53)),
    ] {
        let payload = edit(room.clone(), "/extra", json!([value]));
        bad(name, p, "room", payload, ROOM);
    }
    let deep = nested(127);
    bad(
        "an addition that is nested too deeply",
        p,
        "room",
        edit(room.clone(), "/extra", deep),
        ROOM,
    );
    let newer = edit(room.clone(), "/format", json!(4));
    bad("a newer format", Refused::NewerFormat, "room", newer, ROOM);
    let unreadable = json!({"format": 4, "all": "is different"});
    bad(
        "a newer format that looks different",
        Refused::NewerFormat,
        "members",
        unreadable,
        ROOM,
    );
    let older = edit(room.clone(), "/format", json!(2));
    bad("an older format", Refused::OlderFormat, "room", older, ROOM);
    let text = edit(room.clone(), "/format", json!("3"));
    bad("a format as text", p, "room", text, ROOM);
    let mut none = room.clone();
    none.as_object_mut().unwrap().remove("format");
    bad(
        "a document of the first Alan, without a format",
        p,
        "room",
        none,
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
        p,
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
    // What is sealed. `about` was made for version 1.
    let good_name = list_["members"][0]["name"].as_str().unwrap().to_string();
    let sealed_with = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut bytes = BASE64.decode(good_name.as_bytes()).unwrap();
        change(&mut bytes);
        json!(BASE64.encode(&bytes))
    };
    let long: String = "x".repeat(200);
    let long = sealed(Kind::Label, None, 1, &long);
    for (name, value) in [
        ("a name that is not sealed", json!("Vlad")),
        ("a sealed name for a later version", sealed_with(&|b| b[15] = 8)),
        ("a sealed name for version 0", sealed_with(&|b| b[15] = 0)),
        (
            "a sealed name that is too short",
            sealed_with(&|b| b.truncate(44)),
        ),
        (
            "a sealed name whose length says something",
            sealed_with(&|b| b.push(0)),
        ),
        ("a sealed name that is too long", json!(long)),
        (
            "a sealed name without padding",
            json!(good_name.trim_end_matches('=')),
        ),
    ] {
        let payload = edit(list_.clone(), "/members/0/name", value);
        bad(name, Refused::BadSealed, "members", payload, ROOM);
    }
    for (name, path, value) in [
        (
            "a lock of another length",
            "/members/0/lock",
            json!(BASE64.encode(&[0; 79])),
        ),
        ("a lock for the room key that is none", "/room_lock", json!("")),
        ("sites that are not sealed", "/sites", json!("game")),
        ("older secrets that are not sealed", "/older", json!("x")),
    ] {
        bad(
            name,
            Refused::BadSealed,
            "members",
            edit(list_.clone(), path, value),
            ROOM,
        );
    }
    bad(
        "sites are null",
        p,
        "members",
        edit(list_.clone(), "/sites", json!(null)),
        ROOM,
    );
    let short = edit(list_.clone(), "/secret", json!("ab"));
    bad("a secret with a short name", p, "members", short, ROOM);
    let rules_later = edit(rules_.clone(), "/about", json!(sealed(Kind::About, None, 2, "x")));
    bad(
        "rules sealed for a later version",
        Refused::BadSealed,
        "rules",
        rules_later,
        ROOM,
    );
    let label = edit(
        invite_.clone(),
        "/label",
        json!(sealed(Kind::Label, None, 1, "x")),
    );
    bad(
        "a label with a version",
        Refused::BadSealed,
        "invite",
        label,
        ROOM,
    );
    let label = edit(invite_.clone(), "/label", json!("for Ana"));
    bad(
        "a label that is not sealed",
        Refused::BadSealed,
        "invite",
        label,
        ROOM,
    );
    let lock = edit(invite_.clone(), "/lock", json!("AAAA"));
    bad(
        "an invite with a short lock",
        Refused::BadSealed,
        "invite",
        lock,
        ROOM,
    );
    let name = edit(join_.clone(), "/name", json!("Ana"));
    bad(
        "a join with an open name",
        Refused::BadSealed,
        "join",
        name,
        INVITE,
    );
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
    let m = "members";
    for (name, value) in [
        ("a number of an address above 255", json!(256)),
        ("a negative number of an address", json!(-1)),
        ("a number of an address that is not whole", json!(0.5)),
        ("a number of an address as text", json!("0")),
    ] {
        let payload = edit(list_.clone(), "/members/2/ip_n", value);
        bad(name, p, m, payload, ROOM);
    }
    let mut unnumbered = list_.clone();
    unnumbered["members"][2].as_object_mut().unwrap().remove("ip_n");
    bad("a member without `ip_n`", p, m, unnumbered, ROOM);
    bad(
        "a member twice",
        Refused::Duplicate,
        m,
        edit(list_.clone(), "/members/0/id", hex(2)),
        ROOM,
    );
    let mut same = serde_json::to_value(members(1, &[1, 2])).unwrap();
    for (n, twin) in twins().iter().enumerate() {
        same["members"][n]["id"] = json!(twin.id());
    }
    bad("an address twice", Refused::Duplicate, m, same, ROOM);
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
    // Written, it is only ever true: a front desk that lets `false` through has a list that no Alan reads.
    bad(
        "`machine` is no",
        p,
        m,
        edit(list_.clone(), "/members/2/machine", json!(false)),
        ROOM,
    );
    let many: Vec<_> = (0..251u32)
        .map(|n| edit(list_["members"][1].clone(), "/id", json!(format!("{n:064x}"))))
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
    let machine = change("/machine", json!(false));
    bad("a join where `machine` is no", p, "join", machine, INVITE);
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
    let text = serde_json::to_string(&full_members()).unwrap();
    let twice = text.replace("\"ip_n\":0", "\"ip_n\":0,\"later\":{\"a\":1,\"a\":1}");
    list.push((
        "the same name twice in an addition",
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
    named.sites = sites(6, &[site("game", 3)]);
    let mut renamed = list(6, &[1, 2, 3]);
    renamed.members[2].name = sealed(Kind::Name, Some(id(3)), 6, "other");
    let mut relocked = list(6, &[1, 2, 3]);
    relocked.members[2].lock = secret(0).lock(&id(3), &mut dice(99));
    let mut added = list(6, &[1, 2, 3]);
    added.members[0].more.insert("later".into(), json!(1));
    let mut unlocked = removed(6, &[1, 2], 3);
    unlocked.secret = secret(0).id();
    let mut left_out = list(6, &[1, 2]);
    left_out.removed = vec![];
    let mut moved = list(6, &[1, 2, 3]);
    moved.members[2].ip_n = 1;
    let mut moved_later = moved.clone();
    moved_later.version = 7;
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
    let mut another = list(6, &[1, 2, 3, 4]);
    another.members[3].ip_n = 9;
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
            "an admin removes a member and keeps the secret",
            usual(),
            sign(unlocked, 2),
            Err(Refused::SameSecret),
        ),
        (
            "the room key leaves a member out and keeps the secret",
            usual(),
            sign(left_out, ROOM),
            Err(Refused::SameSecret),
        ),
        (
            "an admin names a member",
            usual(),
            sign(renamed.clone(), 2),
            Err(Refused::NotAllowed),
        ),
        (
            "the room key names a member",
            usual(),
            sign(renamed, ROOM),
            Ok(()),
        ),
        (
            "an admin locks the secret again",
            usual(),
            sign(relocked, 2),
            Ok(()),
        ),
        (
            "an admin's later Alan adds something",
            usual(),
            sign(added, 2),
            Ok(()),
        ),
        (
            "an admin changes the sites",
            usual(),
            sign(named.clone(), 2),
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
            sign(moved.clone(), 2),
            Err(Refused::NotAllowed),
        ),
        (
            "the room key changes an address",
            usual(),
            sign(moved, ROOM),
            Err(Refused::NotAllowed),
        ),
        (
            "an address changes where a version is missing, so that the member may have been away",
            usual(),
            sign(moved_later, ROOM),
            Ok(()),
        ),
        (
            "a new member with another of its addresses",
            usual(),
            sign(another, 2),
            Ok(()),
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
            "a member joins again with another invite",
            invited(),
            sign(join(INVITE, 3), INVITE),
            Err(Refused::AlreadyIn),
        ),
    ];
    let run = |(name, before, then, expected): Case| {
        let mut rooms = Rooms::new(&key(1));
        rooms.add_room(id(ROOM), desk()).unwrap();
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

/// Which addresses follow from a key.
fn addresses() -> Vec<Value> {
    let twins = twins().map(|key| (key.id(), 0));
    let numbers = [0, 1, 2, 127, 255].map(|n| (id(1), n));
    let all = numbers.into_iter().chain([(id(2), 0)]).chain(twins);
    all.map(|(id, n)| json!({"id": id, "n": n, "ip": address(&id, n)}))
        .collect()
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

/// What somebody with the right key can read, and how the parts are made.
fn sealing() -> Value {
    let s = secret(0);
    let bytes = data_encoding::HEXLOWER.encode(&[0x70; 32]);
    let kinds = [
        (Kind::About, "rules/about", None, 3),
        (Kind::Name, "members/name", Some(id(3)), 7),
        (Kind::JoinName, "join/name", Some(id(4)), 0),
        (Kind::Label, "invite/label", Some(id(INVITE)), 0),
        (Kind::Relay, "relay", Some(id(1)), NOW),
    ];
    let texts = kinds.map(|(kind, name, about, version)| {
        let text = sealed(kind, about, version, "Ana");
        assert_eq!(
            s.open::<String>(kind, about.as_ref(), &text).as_deref(),
            Some("Ana")
        );
        json!({"kind": name, "about": about, "version": version, "content": "Ana", "sealed": text})
    });
    let lock = s.lock(&id(3), &mut dice(1));
    assert_eq!(key(3).unlock(&id(ROOM), &s.id(), &lock), Some(s.clone()));
    json!({
        "room": id(ROOM), "secret_bytes": bytes, "secret": s.id(), "texts": texts,
        "lock": {"for": id(3), "lock": lock},
    })
}

fn front_desk() -> Value {
    let nonce = [0xab; 16];
    let key_ = key(0x50);
    let invites = [(id(0x21), None), (id(INVITE), Some(id(4)))];
    let some_keys = [key_.id(), id(1), Id::from_bytes([0; 32])];
    let addresses = [
        "https://alan.example",
        "https://alan.example:8443",
        "http://alan.example",
        "https://alan.example/",
        "https://localhost",
        "https://192.168.1.1",
        "https://nas.local",
    ];
    json!({
        "hello": {"desk": key_.id(), "device": id(1), "nonce": "ab".repeat(16), "sig": hello(&key_, &id(1), &nonce)},
        "pass": {"desk": key_.id(), "pass": id(PASS), "device": id(1), "proof": pass_proof(&key(PASS), &key_.id(), &id(1))},
        "setup": {
            "desk": key_.id(), "setup": id(SETUP), "device": id(1), "proof": setup_proof(&key(SETUP), &key_.id(), &id(1)),
            "owner": id(OWNER), "owner_proof": new_owner_proof(&key(SETUP), &key_.id(), &id(OWNER)),
        },
        "owner": {"desk": key_.id(), "owner": id(OWNER), "device": id(1), "proof": owner_proof(&key(OWNER), &key_.id(), &id(1))},
        "words": some_keys.map(|id| json!({"key": id, "words": words(&id)})),
        "restore": {"room": id(ROOM), "device": id(1), "proof": restore_proof(&key(ROOM), &id(1))},
        "open": {"invites": invites, "hash": open_hash(invites), "of_none": open_hash([])},
        "addresses": addresses.map(|a| json!({"text": a, "ok": check_address(a).is_ok()})),
    })
}

fn known_key(name: &str, key: &Secret) -> Value {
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
    let headers = request::sign(
        &key(1),
        "POST",
        "alan.example:8443",
        "/v1/rooms?x=1",
        NOW,
        &nonce,
        body,
    );
    let code = InviteCode {
        room: id(ROOM),
        key: key(INVITE),
        desk: desk(),
    };
    let backup = Code::RoomBackup {
        key: key(ROOM),
        desk: desk(),
    };
    let pass = PassCode {
        key: key(PASS),
        name: "Ana’s front desk".into(),
        desk: desk(),
    };
    let setup = Code::Setup {
        key: key(SETUP),
        desk: desk(),
    };
    let owner = Code::OwnerBackup {
        key: key(OWNER),
        desk: desk(),
    };
    let others = [
        ("pass", Code::Pass(pass)),
        ("setup", setup),
        ("owner_backup", owner),
    ];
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
            answers with a conflict. `sealing` shows what members read, and the front desk never can.",
        "now": NOW,
        "max_envelope_bytes": MAX_ENVELOPE,
        "keys": [
            known_key("creator's device", &key(1)), known_key("admin", &key(2)), known_key("member", &key(3)),
            known_key("newcomer", &key(4)), known_key("stranger", &key(5)), known_key("removed", &key(8)),
            known_key("blocked", &key(9)), known_key("room", &key(ROOM)), known_key("invite", &key(INVITE)),
            known_key("closed invite", &key(0x21)), known_key("owner", &key(OWNER)),
            known_key("pass", &key(PASS)), known_key("setup", &key(SETUP)),
        ],
        "valid": valid,
        "sealing": sealing(),
        "front_desk": front_desk(),
        "refused": refused,
        "sequences": sequences(),
        "names": names.map(|n| json!({"text": n, "ok": check_name(n).is_ok()})),
        "display_names": display_names.map(|n| json!({"text": n, "ok": check_display_name(n).is_ok()})),
        "display_name_refused_ranges": ranges,
        "addresses": addresses(),
        "relays": relays.map(|r| json!({"text": r, "ok": check_relay(r).is_ok()})),
        "request": {
            "method": "POST", "host": "alan.example:8443", "path": "/v1/rooms?x=1", "body": String::from_utf8_lossy(body),
            "headers": headers.into_iter().collect::<std::collections::BTreeMap<_, _>>(),
        },
        "registration_proofs": registration_proofs(),
        "codes": {
            "invite": code.encode(), "link": code.link(),
            "desk": desk(), "room": id(ROOM), "invite_id": id(INVITE), "backup_of_room_key": backup.encode(),
            "others": others.map(|(kind, code)| json!({"kind": kind, "code": code.encode(), "link": code.link()})),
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
