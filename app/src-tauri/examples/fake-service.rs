//! A stand-in for the service, for work on the window. It speaks the pipe protocol and plays a scenario; it touches
//! neither the network nor any file, and each connection has a world of its own.
//!
//!     cargo run -p alan-app --example fake-service [scenario] [on]
//!
//! Then either `npm run dev` for a look in a browser (http://localhost:5174/?scenario=crowd&on), or a debug build of
//! the app with ALAN_PIPE set to the pipe that this program names.
//!
//! Scenarios: friends, first-start, no-rooms, alone, nobody, crowd, admin, hostile, declined, desks, and every problem code.

#[path = "../src/request.rs"]
mod request;

use std::collections::BTreeMap;
use std::io;
use std::time::Duration;

use request::{Request, Rules, Who};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::time::Instant;

const PROBLEMS: &[&str] = &[
    "no_internet",
    "desk_down",
    "desk_changed",
    "older_desk",
    "range_in_use",
    "adapter_failed",
    "clock_wrong",
    "update_needed",
    "identity_damaged",
    "name_lookup_bypassed",
];
const DAY: u64 = 86_400;

/// The front desk of most scenarios, and two more of the scenario `desks`.
const DESK: u64 = 5000;
const SECOND: u64 = 5001;
const THIRD: u64 = 5002;
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

type Answer = Result<Value, &'static str>;

struct World {
    state: Value,
    admin: bool,
    declines: bool,
    /// Who is there once the power is on: path and delay.
    here: BTreeMap<String, (&'static str, u64)>,
    problem: Option<&'static str>,
    next: Option<(Instant, &'static str)>,
    devices: Vec<Value>,
    passes: Vec<Value>,
    ticks: u64,
    changed: bool,
}

fn now() -> u64 {
    std::time::UNIX_EPOCH.elapsed().unwrap().as_secs()
}

fn id(n: u64) -> String {
    format!(
        "{:064x}",
        u128::from(n + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c835)
    )
}

fn member(n: u64, name: &str, admin: bool) -> Value {
    let ip = format!("10.213.{}.{}", 1 + n / 200, 7 + n % 200);
    json!({"id": id(n), "name": name, "ip": ip, "online": false, "path": "none", "rtt_ms": null, "admin": admin, "owner": false, "only": null, "machine": false})
}

fn machine(n: u64, name: &str) -> Value {
    let mut machine = member(n, name, false);
    machine["machine"] = true.into();
    machine
}

/// The first member is this device. A room of somebody else belongs to the second.
fn room(n: u64, name: &str, role: &str, mut members: Vec<Value>) -> Value {
    let (owner, admin) = (role == "owner", role != "member");
    if let Some(first) = members.first_mut() {
        first["admin"] = false.into();
    }
    if let Some(of) = members.get_mut(usize::from(!owner)) {
        of["admin"] = false.into();
        of["owner"] = true.into();
    }
    for member in &mut members {
        let plain = member["name"].as_str().unwrap().to_lowercase();
        let words = plain.split(|c: char| !c.is_ascii_alphanumeric());
        let slug = words.filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
        member["full"] = (!slug.is_empty()).then(|| format!("{slug}.{name}.alan")).into();
    }
    json!({
        "id": id(1000 + n), "name": name, "desk": id(DESK), "on": true, "dead": false, "expires": now() + 24 * DAY, "role": role,
        "may": {"invite": true, "remove": admin, "names": admin, "rules": owner},
        "rules": {"invite": "members", "remove": "admins", "names_by": "admins"},
        "members": members, "sites": [], "hosted": [], "invites": []
    })
}

/// Those of the home server have a certificate.
fn site(n: u64, name: &str, full: &str, device: u64) -> Value {
    json!({"id": id(n), "name": name, "full": full, "device": id(device), "https": device == 9})
}

fn desk(id: &str, address: &str, name: Option<&str>, create: bool, owner: bool) -> Value {
    json!({
        "id": id, "address": address, "words": words(id), "name": name, "up": true, "create": create, "owner": owner,
        "invites_let_in": true
    })
}

/// Not the words of the contract, which come from a longer list, but as different for each key.
fn words(key: &str) -> String {
    const WORDS: [&str; 16] = [
        "amber", "tiger", "moon", "river", "copper", "lantern", "maple", "comet", "harbor", "violet",
        "falcon", "pebble", "meadow", "anchor", "thunder", "saffron",
    ];
    let bytes = key.as_bytes();
    let word = |from: usize| WORDS[bytes[from..from + 9].iter().map(|b| *b as usize).sum::<usize>() % 16];
    [word(3), word(21), word(43)].join("-")
}

fn desks(scenario: &str) -> Vec<Value> {
    let runs = matches!(scenario, "admin" | "friends" | "declined" | "hostile" | "desks");
    let own = desk(
        &id(DESK),
        "desk.example.com",
        Some("Vlad's front desk"),
        runs,
        runs,
    );
    match scenario {
        "first-start" => vec![],
        "hostile" => vec![desk(
            &id(DESK),
            "desk.example.com",
            Some("\u{202e}<b>ksed</b>"),
            true,
            true,
        )],
        "desks" => vec![
            own,
            desk(
                &id(SECOND),
                "the-cousins-very-own-front-desk.example.org",
                Some("Constantin-Alexandru Brâncoveanu"),
                true,
                true,
            ),
            desk(&id(THIRD), "games.example.net", None, false, false),
        ],
        _ => vec![own],
    }
}

fn pass(n: u64, note: &str, (used, uses): (u32, u32), hours: i64, create: bool) -> Value {
    json!({"pass": id(n), "note": note, "uses": uses, "used": used, "expires": now() as i64 + hours * 3600, "create": create})
}

impl World {
    fn new(scenario: &str, on: bool) -> World {
        let problem = PROBLEMS.iter().find(|code| **code == scenario).copied();
        let me = |admin| member(0, "Vlad", admin);
        let mut here = BTreeMap::new();
        let mut rooms = match scenario {
            "first-start" | "no-rooms" => vec![],
            "alone" => vec![room(0, "treehouse", "owner", vec![me(true)])],
            "nobody" => vec![room(0, "treehouse", "member", vec![])],
            "crowd" => {
                let first = [
                    "Ana-Maria",
                    "Ștefăniță",
                    "Bob",
                    "Zoltán",
                    "李小龙",
                    "X",
                    "Constantin-Alexandru Brâncoveanu",
                ];
                let mut members = vec![me(true)];
                for n in 1..60u64 {
                    let name = first[n as usize % first.len()];
                    let name = if n > 7 {
                        format!("{} {n}", name.chars().take(28).collect::<String>())
                    } else {
                        name.into()
                    };
                    members.push(member(n, &name, n == 3));
                    if n % 5 != 0 {
                        here.insert(
                            id(n),
                            if n % 4 == 0 {
                                ("relayed", 90 + n * 7)
                            } else {
                                ("direct", 4 + n)
                            },
                        );
                    }
                }
                vec![room(0, "saturday-night-lan-party-bucuresti", "owner", members)]
            }
            _ => friends(scenario, me(true), &mut here),
        };
        if scenario == "crowd" {
            rooms[0]["sites"] = json!([site(
                4001,
                "minecraft",
                "minecraft.saturday-night-lan-party-bucuresti.alan",
                3
            )]);
        }
        // The service begins with the name of the computer, and gives an address with the first room
        let name = if scenario == "first-start" {
            "DESKTOP-4F2K"
        } else {
            "Vlad"
        };
        let state = json!({
            "event": "state", "power": "off", "problem": null,
            "me": {"id": id(0), "name": name, "ip": (scenario != "first-start").then_some("10.213.1.7")},
            "relay": null, "relay_host": null, "lan_room": null, "find_lan_games": false, "rooms": rooms, "hosting": [],
            "desks": desks(scenario)
        });
        let devices = [("Vlad", 0), ("Maria", 1), ("Andrei", 2), ("Ioana", 3), ("Radu", 4), ("Gabi's old laptop", 5)]
            .into_iter()
            .map(|(name, n)| {
                json!({"id": id(n), "name": name, "ip": member(n, "", false)["ip"], "last_seen": now() - n * n * 40_000,
                       "version": if n == 5 { "0.0.9" } else { "0.1.0" }, "online": n < 3, "creator": n < 2, "banned": n == 5})
            })
            .collect();
        let mut world = World {
            state,
            admin: matches!(scenario, "admin" | "friends" | "declined" | "hostile" | "desks"),
            declines: scenario == "declined",
            here,
            problem,
            next: None,
            devices,
            passes: vec![
                pass(
                    8001,
                    if scenario == "hostile" {
                        "<b>Sorin</b>"
                    } else {
                        "School friends"
                    },
                    (2, 10),
                    90,
                    false,
                ),
                pass(8002, "", (0, 1), 160, true),
                pass(8003, "Gabi", (1, 1), 50, false),
                pass(8004, "Last summer", (3, 5), -30, false),
            ],
            ticks: 0,
            changed: true,
        };
        if problem == Some("identity_damaged") {
            world.state["me"] = json!({"id": "", "name": "", "ip": null});
            world.state["rooms"] = json!([]);
        }
        if on {
            world.power("on");
        } else if problem == Some("identity_damaged") || problem == Some("update_needed") {
            world.state["problem"] = json!({"code": scenario, "message": "from the stand-in"});
        }
        world
    }

    fn power(&mut self, to: &'static str) {
        self.next = match to {
            "starting" => Some((Instant::now() + Duration::from_millis(1400), "on")),
            "stopping" => Some((Instant::now() + Duration::from_millis(500), "off")),
            _ => None,
        };
        self.state["power"] = to.into();
        self.state["problem"] = Value::Null;
        if let ("on", Some(code)) = (to, self.problem) {
            self.state["problem"] = json!({"code": code, "message": "from the stand-in"});
            if !["name_lookup_bypassed", "desk_down", "desk_changed", "older_desk"].contains(&code) {
                self.state["power"] = "off".into();
            }
        }
        self.state["relay"] = Value::Null;
        if self.state["power"] == "on" {
            self.state["relay"] = json!({"host": "euc1-1.relay.n0.iroh.link", "own": false});
        }
        self.spread();
    }

    /// Who is there follows from the power and from the switches of the rooms.
    fn spread(&mut self) {
        let on = self.state["power"] == "on";
        let me = self.state["me"]["id"].clone();
        for room in self.state["rooms"].as_array_mut().unwrap() {
            let open = on && room["on"] == true && room["dead"] == false;
            for member in room["members"].as_array_mut().unwrap() {
                let found = self.here.get(member["id"].as_str().unwrap()).filter(|_| open);
                member["online"] = (found.is_some() || (open && member["id"] == me)).into();
                member["path"] = found.map_or("none", |(path, _)| path).into();
                member["rtt_ms"] = found.map(|(_, rtt)| rtt + self.ticks % 3).into();
            }
        }
        self.changed = true;
    }

    fn tick(&mut self) {
        if let Some((_, to)) = self.next.take_if(|(at, _)| *at <= Instant::now()) {
            self.power(to);
        }
        self.ticks += 1;
        if self.ticks.is_multiple_of(20) && self.state["power"] == "on" {
            self.spread();
        }
    }

    fn room(&mut self, id: &str) -> Result<&mut Value, &'static str> {
        self.state["rooms"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|room| room["id"] == id)
            .ok_or("not_found")
    }

    fn answer(&mut self, request: Request) -> Answer {
        self.changed = true;
        let nothing = Ok(json!({}));
        match request {
            Request::Hello { protocol: 2 } => {
                return Ok(json!({
                    "version": env!("CARGO_PKG_VERSION"), "id": id(0), "admin": self.admin, "state": self.state
                }));
            }
            Request::Hello { .. } => return Err("bad_request"),
            Request::On {} => self.power("starting"),
            Request::Off {} => self.power("stopping"),
            Request::SetName { name } => {
                if name.is_empty() || name.chars().count() > 32 || name.chars().any(char::is_control) {
                    return Err("bad_request");
                }
                self.state["me"]["name"] = name.into();
            }
            Request::Join { code } => return self.join(&code),
            Request::Leave { room } | Request::DeleteRoom { room } => {
                self.room(&room)?;
                self.state["rooms"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|other| other["id"] != room.as_str());
                self.state["hosting"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|game| game["room"] != room.as_str());
            }
            Request::SwitchRoom { room, on } => {
                self.room(&room)?["on"] = on.into();
                self.spread();
            }
            Request::LanRoom { room } => {
                if let Some(room) = &room {
                    self.room(room)?;
                }
                self.state["lan_room"] = room.into();
            }
            Request::FindLanGames { on } => self.state["find_lan_games"] = on.into(),
            Request::Host { room, ports, label } => {
                let game = id(6000 + self.ticks);
                let me = self.state["me"]["id"].clone();
                let hosted = json!({"id": game, "label": label, "by": me, "ports": ports});
                self.room(&room)?["hosted"].as_array_mut().unwrap().push(hosted);
                let hosting = json!({"id": game, "label": label, "room": room, "ports": ports});
                self.state["hosting"].as_array_mut().unwrap().push(hosting);
                return Ok(json!({"game": game}));
            }
            Request::Unhost { game: id } => {
                self.state["hosting"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|game| game["id"] != id.as_str());
                for room in self.state["rooms"].as_array_mut().unwrap() {
                    let hosted = room["hosted"].as_array_mut().unwrap();
                    hosted.retain(|game| game["id"] != id.as_str());
                }
            }
            Request::CreateRoom { name, desk } => {
                let allowed: Vec<String> = self.state["desks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|desk| desk["create"] == true)
                    .map(|desk| desk["id"].as_str().unwrap().to_owned())
                    .collect();
                let desk = match desk {
                    Some(desk) if allowed.contains(&desk) => desk,
                    None if allowed.len() > 1 => return Err("which_desk"),
                    None if allowed.len() == 1 => allowed[0].clone(),
                    _ => return Err("not_allowed"),
                };
                let mut me = member(0, "", true);
                me["name"] = self.state["me"]["name"].clone();
                let mut new = room(self.ticks + 50, &name, "owner", vec![me]);
                new["desk"] = desk.into();
                let id = new["id"].clone();
                self.state["rooms"].as_array_mut().unwrap().push(new);
                self.spread();
                return Ok(
                    // As long as a real one of a front desk with a long address
                    json!({"room": id, "backup": "Q8ZTC-2MKRW-H5XVN-0PGJ7-YD3SA-9BFE4-WT6QM-C1RZK-78VHX-NP2GD-J4YS5-AF9TB-E3W0M-QKC7R-ZX1VH-6NGP8-DY2J4-SB5FA-T9EMW-0QRKC-7Q2MX-K9R4T-0VBNC-E5WHZ-3JYPD-8GSAF-M1XK6-TR2V9-C4NQH-W7E0B-ZJ5"}),
                );
            }
            Request::ReadCode { text } => {
                let code = Code::read(&text).ok_or("bad_code")?;
                let mut answer = json!({
                    "kind": code.kind, "address": code.address, "words": words(&code.desk), "known": self.desk(&code.desk).is_ok()
                });
                if let Some(name) = code.name {
                    answer["name"] = name.into();
                }
                return Ok(answer);
            }
            Request::AddDesk { code } => return self.add_desk(&code),
            Request::RestoreRoom { code } => {
                let code = Code::read(&code)
                    .filter(|code| code.kind == "room_backup")
                    .ok_or("bad_request")?;
                code.refusal()?;
                self.know(&code, false, false);
                let mut me = member(0, "", true);
                me["name"] = self.state["me"]["name"].clone();
                let mut new = room(78, "attic", "owner", vec![me]);
                new["desk"] = code.desk.into();
                let id = new["id"].clone();
                self.state["rooms"].as_array_mut().unwrap().push(new);
                self.spread();
                return Ok(json!({"room": id}));
            }
            Request::BackupKept { desk } => {
                self.own_desk(&desk)?;
            }
            Request::ForgetDesk { desk } => {
                self.desk(&desk)?;
                if self.state["rooms"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|room| room["desk"] == desk.as_str())
                {
                    return Err("has_rooms");
                }
                if self.desk(&desk)?["owner"] == true {
                    return Err("only_owner");
                }
                let desks = self.state["desks"].as_array_mut().unwrap();
                desks.retain(|one| one["id"] != desk.as_str());
            }
            Request::MakePass {
                desk,
                name,
                uses,
                days,
                create,
                note,
            } => {
                self.own_desk(&desk)?;
                let length = name.chars().count();
                if !(1..=50).contains(&uses) || !(1..=30).contains(&days) || !(1..=32).contains(&length) {
                    return Err("bad_request");
                }
                self.ticks += 1;
                let pass = pass(8100 + self.ticks, &note, (0, uses), i64::from(days) * 24, create);
                let key = pass["pass"].clone();
                self.passes.push(pass);
                let address = self.desk(&desk)?["address"].as_str().unwrap().to_owned();
                let code = code_of(0x23, &[&desk, key.as_str().unwrap()], Some(&name), &address);
                return Ok(json!({"pass": key, "link": format!("https://{address}/i#{code}")}));
            }
            Request::ClosePass { desk, pass } => {
                self.own_desk(&desk)?;
                self.passes.retain(|one| one["pass"] != pass.as_str());
            }
            Request::Passes { desk } => {
                self.own_desk(&desk)?;
                return Ok(json!({"passes": self.passes}));
            }
            Request::DeskRules { desk, invites_let_in } => {
                self.own_desk(&desk)?;
                if self.declines {
                    return Err("not_changed");
                }
                self.desk(&desk)?["invites_let_in"] = invites_let_in.into();
            }
            Request::Rules(rules) => self.rules(rules)?,
            Request::Invite { room, label, hours } => {
                self.ticks += 1;
                let key = id(3000 + self.ticks);
                let of_room = self.room(&room)?;
                // One hour less than asked for, so that the window has to show this end and not its own
                let hours = if of_room["role"] == "member" {
                    hours.min(72) - 1
                } else {
                    hours
                };
                let expires = now() + u64::from(hours) * 3600;
                let invites = of_room["invites"].as_array_mut().unwrap();
                invites.push(json!({"invite": key, "label": label, "expires": expires, "mine": true}));
                return Ok(
                    json!({"link": format!("https://desk.example.com/i#{}", code_of(3, &[&room, &id(3100), &id(DESK)], None, "desk.example.com")), "expires": expires}),
                );
            }
            Request::CancelInvite { room, invite } => {
                let invites = self.room(&room)?["invites"].as_array_mut().unwrap();
                invites.retain(|open| open["invite"] != invite.as_str());
                if invite == id(3003) {
                    return Err("used");
                }
            }
            Request::RemoveMember { room, device } => {
                self.room(&room)?["members"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|member| member["id"] != device.as_str());
            }
            Request::SetOnly { room, device, only } => {
                let members = self.room(&room)?["members"].as_array_mut().unwrap();
                members
                    .iter_mut()
                    .find(|member| member["id"] == device.as_str())
                    .ok_or("not_found")?["only"] = only.into();
            }
            Request::SetMachine {
                room,
                device,
                machine,
            } => {
                let members = self.room(&room)?["members"].as_array_mut().unwrap();
                members
                    .iter_mut()
                    .find(|member| member["id"] == device.as_str())
                    .ok_or("not_found")?["machine"] = machine.into();
            }
            Request::SetSite { room, name, device } => {
                let site = id(7000 + self.ticks);
                let room = self.room(&room)?;
                let full = format!("{name}.{}.alan", room["name"].as_str().unwrap());
                let new = json!({"id": site, "name": name, "full": full, "device": device, "https": false});
                room["sites"].as_array_mut().unwrap().push(new);
                return Ok(json!({"site": site}));
            }
            Request::RemoveSite { room, site } => {
                let sites = self.room(&room)?["sites"].as_array_mut().unwrap();
                sites.retain(|other| other["id"] != site.as_str());
            }
            Request::RelayHost { on, url } => self.state["relay_host"] = json!({"on": on, "url": url}),
            Request::AdminOverview { ref desk }
            | Request::AdminCreators { ref desk, .. }
            | Request::AdminBan { ref desk, .. } => {
                self.own_desk(desk)?;
                return self.admin(request);
            }
        }
        nothing
    }

    fn rules(&mut self, rules: Rules) -> Result<(), &'static str> {
        if [rules.remove, rules.names_by].contains(&Some(Who::Members)) {
            return Err("bad_right");
        }
        let room = self.room(&rules.room)?;
        if room["role"] != "owner" {
            return Err("not_allowed");
        }
        if let Some(name) = rules.name {
            room["name"] = name.into();
        }
        for (field, who) in [
            ("invite", rules.invite),
            ("remove", rules.remove),
            ("names_by", rules.names_by),
        ] {
            if let Some(who) = who {
                room["rules"][field] = json!(who);
            }
        }
        if let Some(admins) = rules.admins {
            for member in room["members"].as_array_mut().unwrap() {
                member["admin"] = admins.iter().any(|id| member["id"] == id.as_str()).into();
            }
        }
        Ok(())
    }

    fn desk(&mut self, id: &str) -> Result<&mut Value, &'static str> {
        self.state["desks"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|desk| desk["id"] == id)
            .ok_or("not_found")
    }

    fn own_desk(&mut self, id: &str) -> Result<(), &'static str> {
        match self.desk(id)?["owner"] == true {
            true => Ok(()),
            false => Err("not_allowed"),
        }
    }

    /// Adds the front desk of a code, or a right there.
    fn know(&mut self, code: &Code, create: bool, owner: bool) {
        if self.desk(&code.desk).is_err() {
            let new = desk(&code.desk, &code.address, code.name.as_deref(), false, false);
            self.state["desks"].as_array_mut().unwrap().push(new);
        }
        let desk = self.desk(&code.desk).unwrap();
        for (right, given) in [("create", create), ("owner", owner)] {
            if given {
                desk[right] = true.into();
            }
        }
    }

    /// A pass that ends in 5 allows rooms.
    fn add_desk(&mut self, text: &str) -> Answer {
        let code = Code::read(text).ok_or("bad_code")?;
        code.refusal()?;
        let owner = matches!(code.kind, "setup" | "owner_backup");
        if !owner && code.kind != "pass" {
            return Err("bad_request");
        }
        self.know(&code, owner || text.ends_with('5'), owner);
        let mut answer = json!({"desk": code.desk});
        if code.kind == "setup" {
            answer["backup"] = "9H4TN-2KXWM-7QRB0-VC8JE-5ZYPD-3GSAF-M1XK6-TR2V9-C4NQH-W7E0B-QK7".into();
        }
        Ok(answer)
    }

    fn join(&mut self, text: &str) -> Answer {
        let code = Code::read(text)
            .filter(|code| code.kind == "invite")
            .ok_or("bad_code")?;
        code.refusal()?;
        self.know(&code, false, false);
        let mut me = member(0, "", false);
        me["name"] = self.state["me"]["name"].clone();
        let mut new = room(
            77,
            "summer-house",
            "member",
            vec![me, member(40, "Mihai", true), member(41, "Elena", false)],
        );
        new["desk"] = code.desk.into();
        self.here.insert(id(40), ("direct", 21));
        let id = new["id"].clone();
        if self.room(id.as_str().unwrap()).is_err() {
            self.state["rooms"].as_array_mut().unwrap().push(new);
        }
        self.state["me"]["ip"] = "10.213.1.7".into();
        self.spread();
        Ok(json!({"room": id}))
    }

    fn admin(&mut self, request: Request) -> Answer {
        if !self.admin {
            return Err("not_allowed");
        }
        let set = |devices: &mut Vec<Value>, id: String, field: &str, value: bool| {
            let device = devices
                .iter_mut()
                .find(|device| device["id"] == id.as_str())
                .ok_or("not_found")?;
            device[field] = value.into();
            Ok::<_, &'static str>(())
        };
        // As if the user had said no to Windows, or to the program with admin rights.
        if self.declines && !matches!(request, Request::AdminOverview { .. }) {
            return Err("not_changed");
        }
        match request {
            Request::AdminCreators { device, allowed, .. } => {
                set(&mut self.devices, device, "creator", allowed)?
            }
            Request::AdminBan { device, banned, .. } => set(&mut self.devices, device, "banned", banned)?,
            _ => {
                let mut rooms: Vec<Value> = self.state["rooms"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|room| {
                        let members = room["members"].as_array().unwrap();
                        let online = members.iter().filter(|member| member["online"] == true).count();
                        json!({"id": room["id"], "name": room["name"], "created_by": id(0), "members": members.len(), "online": online})
                    })
                    .collect();
                rooms.push(
                    json!({"id": id(2000), "name": null, "created_by": id(1), "members": 4, "online": 0}),
                );
                return Ok(json!({"rooms": rooms, "devices": self.devices, "passes": self.passes}));
            }
        }
        Ok(json!({}))
    }
}

fn friends(scenario: &str, me: Value, here: &mut BTreeMap<String, (&'static str, u64)>) -> Vec<Value> {
    here.extend([
        (id(1), ("direct", 18)),
        (id(2), ("direct", 31)),
        (id(3), ("relayed", 142)),
        (id(9), ("direct", 2)),
    ]);
    let odd = if scenario == "hostile" {
        "<img src=x onerror=alert(1)>"
    } else {
        "Ioana"
    };
    let members = vec![
        me.clone(),
        member(1, "Maria", true),
        member(2, "Andrei", false),
        member(3, odd, false),
        member(4, "Radu", false),
        machine(9, "home-server"),
    ];
    let mut treehouse = room(0, "treehouse", "owner", members);
    treehouse["sites"] = json!([
        site(4001, "minecraft", "minecraft.treehouse.alan", 1),
        site(4002, "my-game", "my-game.treehouse.alan", 9)
    ]);
    let label = if scenario == "hostile" {
        "\u{202e}<b>gnp.exe</b>"
    } else {
        "OpenTTD"
    };
    treehouse["hosted"] = json!([
        {"id": id(4101), "label": label, "by": id(2), "ports": [{"proto": "tcp", "port": 3979}, {"proto": "udp", "port": 3979}]},
        {"id": id(4102), "label": "My game", "by": id(9), "ports": [{"proto": "tcp", "port": 443}, {"proto": "tcp", "port": 11100}]}
    ]);
    let invite = |n, label, days: u64, mine| json!({"invite": id(n), "label": label, "expires": now() + days * DAY, "mine": mine});
    let guest = if scenario == "hostile" { odd } else { "Sorin" };
    treehouse["invites"] = json!([
        invite(3001, guest, 1, true),
        invite(3002, "", 6, true),
        invite(3003, "Gabi", 2, false)
    ]);
    let mut home = room(
        1,
        "my-things",
        "owner",
        vec![me.clone(), machine(9, "home-server"), machine(10, "old-laptop")],
    );
    home["sites"] = json!([site(4003, "books", "books.my-things.alan", 9)]);
    home["hosted"] =
        json!([{"id": id(4103), "label": "Photos", "by": id(10), "ports": [{"proto": "tcp", "port": 80}]}]);
    let mut cousins = room(
        2,
        "cousins",
        "member",
        vec![
            me.clone(),
            member(20, "Dragoș", true),
            member(21, "Ilinca", false),
        ],
    );
    cousins["on"] = false.into();
    cousins["invites"] = json!([invite(3004, "Bogdan", 2, true), invite(3005, "Alina", 1, false)]);
    let mut old = room(3, "summer-2025", "member", vec![me, member(22, "Paul", true)]);
    old["dead"] = true.into();
    vec![treehouse, home, cousins, old]
}

/// What is in a code. The keys and the checksum of these lead nowhere.
struct Code {
    kind: &'static str,
    desk: String,
    name: Option<String>,
    address: String,
    last: char,
}

impl Code {
    /// Takes a link, a bare code, or a file with one of them and at most one line end.
    fn read(text: &str) -> Option<Code> {
        let line = text.strip_suffix('\n').unwrap_or(text);
        let line = line.strip_suffix('\r').unwrap_or(line).trim_matches(' ');
        let code = line.rsplit('#').next()?;
        if line.contains(char::is_whitespace) {
            return None;
        }
        let (mut bytes, mut bits, mut count) = (vec![], 0u32, 0);
        for letter in code.bytes().filter(|letter| *letter != b'-') {
            let letter = match letter.to_ascii_uppercase() {
                b'O' => b'0',
                b'I' | b'L' => b'1',
                other => other,
            };
            bits = (bits << 5 | ALPHABET.iter().position(|one| *one == letter)? as u32) & 0xfff;
            count += 5;
            if count >= 8 {
                count -= 8;
                bytes.push((bits >> count) as u8);
            }
        }
        let kind = match bytes.first()? {
            0x03 => "invite",
            0x23 => "pass",
            0x33 => "setup",
            0x43 => "room_backup",
            0x53 => "owner_backup",
            _ => return None,
        };
        let key = |n: usize| {
            let bytes = bytes.get(1 + n * 32..33 + n * 32)?;
            Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>())
        };
        // Where the front desk's key stands, and where the keys end
        let (desk, end) = match kind {
            "invite" => (key(2)?, 97),
            "room_backup" => (key(1)?, 65),
            _ => (key(0)?, 65),
        };
        let rest = bytes.get(end..bytes.len() - 2)?;
        let (name, address) = match kind {
            "pass" => {
                let (length, rest) = rest.split_first()?;
                let (name, address) = rest.split_at_checked(usize::from(*length))?;
                (Some(String::from_utf8(name.to_vec()).ok()?), address)
            }
            _ => (None, rest),
        };
        let address = String::from_utf8(address.to_vec()).ok()?;
        let good = |c: char| c.is_ascii_alphanumeric() || ".-:".contains(c);
        let hidden = name.as_ref().is_some_and(|name| {
            !(1..=32).contains(&name.chars().count())
                || name.chars().any(|c| c.is_control() || c == '\u{202e}')
        });
        let last = code.chars().last()?;
        (address.contains('.') && address.chars().all(good) && !hidden).then_some(Code {
            kind,
            desk,
            name,
            address,
            last,
        })
    }

    /// The end of a code says what the front desk does with it.
    fn refusal(&self) -> Result<(), &'static str> {
        Err(match (self.last, self.kind) {
            ('1', "invite") => "used",
            ('2', "invite") => "expired",
            ('3', "invite") => "not_found",
            ('4', "invite") => "pass_needed",
            ('1', "setup") => "setup_over",
            ('1', _) => "not_let_in",
            ('6', _) => "desk_down",
            _ => return Ok(()),
        })
    }
}

/// A code as in the contract. The checksum makes its end a 0, which the stand-in does not refuse.
fn code_of(kind: u8, keys: &[&str], name: Option<&str>, address: &str) -> String {
    let mut bytes = vec![kind];
    for key in keys {
        bytes.extend(
            (0..64)
                .step_by(2)
                .map(|i| u8::from_str_radix(&key[i..i + 2], 16).unwrap()),
        );
    }
    if let Some(name) = name {
        bytes.push(name.len() as u8);
        bytes.extend(name.bytes());
    }
    bytes.extend(address.bytes());
    bytes.extend([0x0b, 0]);
    let (mut code, mut bits, mut count) = (String::new(), 0u32, 0);
    for byte in bytes {
        bits = bits << 8 | u32::from(byte);
        count += 8;
        while count >= 5 {
            count -= 5;
            code.push(ALPHABET[(bits >> count & 31) as usize] as char);
        }
    }
    if count > 0 {
        code.push(ALPHABET[(bits << (5 - count) & 31) as usize] as char);
    }
    code.as_bytes()
        .chunks(5)
        .map(|group| std::str::from_utf8(group).unwrap())
        .collect::<Vec<_>>()
        .join("-")
}

async fn serve(stream: impl AsyncRead + AsyncWrite, scenario: String, on: bool) -> io::Result<()> {
    let (read, mut write) = tokio::io::split(stream);
    let mut lines = BufReader::new(read).lines();
    let mut world = World::new(&scenario, on);
    let mut clock = tokio::time::interval(Duration::from_millis(100));
    let mut last = Instant::now() - Duration::from_secs(1);
    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Some(line) = line? else { return Ok(()) };
                let mut request: Value = serde_json::from_str(&line)?;
                let id = request.as_object_mut().and_then(|request| request.remove("id"));
                // Only the stand-in knows this one: the browser picks a scenario by its address.
                let answer = if request["do"] == "scenario" {
                    world = World::new(request["name"].as_str().unwrap_or_default(), request["on"] == true);
                    Ok(json!({}))
                } else {
                    serde_json::from_value(request).map_err(|_| "bad_request").and_then(|request| world.answer(request))
                };
                let mut answer = answer.unwrap_or_else(|code| json!({"ok": false, "error": code, "message": "from the stand-in"}));
                answer["id"] = json!(id);
                if answer["ok"].is_null() {
                    answer["ok"] = true.into();
                }
                write.write_all(format!("{answer}\n").as_bytes()).await?;
            }
            _ = clock.tick() => world.tick(),
        }
        if world.changed && last.elapsed() >= Duration::from_millis(100) {
            world.changed = false;
            last = Instant::now();
            write.write_all(format!("{}\n", world.state).as_bytes()).await?;
        }
    }
}

#[tokio::main]
async fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let scenario = args.first().cloned().unwrap_or_else(|| "friends".into());
    let on = args.get(1).is_some_and(|arg| arg == "on");
    let path = std::env::var("ALAN_PIPE").unwrap_or_else(|_| default_path().into());
    println!("{path}");
    listen(&path, scenario, on).await
}

#[cfg(windows)]
fn default_path() -> &'static str {
    r"\\.\pipe\alan-dev"
}

#[cfg(unix)]
fn default_path() -> &'static str {
    "/tmp/alan-dev.sock"
}

#[cfg(windows)]
async fn listen(path: &str, scenario: String, on: bool) -> io::Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;
    let mut server = ServerOptions::new().first_pipe_instance(true).create(path)?;
    loop {
        server.connect().await?;
        let connected = std::mem::replace(&mut server, ServerOptions::new().create(path)?);
        tokio::spawn(serve(connected, scenario.clone(), on));
    }
}

#[cfg(unix)]
async fn listen(path: &str, scenario: String, on: bool) -> io::Result<()> {
    let _ = std::fs::remove_file(path);
    let listener = tokio::net::UnixListener::bind(path)?;
    loop {
        let (connected, _) = listener.accept().await?;
        tokio::spawn(serve(connected, scenario.clone(), on));
    }
}
