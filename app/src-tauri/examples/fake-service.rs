//! A stand-in for the service, for work on the window. It speaks the pipe protocol and plays a scenario; it touches
//! neither the network nor any file, and each connection has a world of its own.
//!
//!     cargo run -p alan-app --example fake-service [scenario] [on]
//!
//! Then either `npm run dev` for a look in a browser (http://localhost:5174/?scenario=crowd&on), or a debug build of
//! the app with ALAN_PIPE set to the pipe that this program names.
//!
//! Scenarios: friends, first-start, no-rooms, alone, nobody, crowd, admin, hostile, declined, and every problem code.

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
    json!({
        "id": id(1000 + n), "name": name, "desk": id(5000), "on": true, "dead": false, "expires": now() + 24 * DAY, "role": role,
        "may": {"invite": true, "remove": admin, "names": admin, "rules": owner},
        "rules": {"invite": "members", "remove": "admins", "names_by": "admins"},
        "members": members, "sites": [], "hosted": [], "invites": []
    })
}

/// Those of the home server have a certificate, and a short name.
fn site(n: u64, name: &str, full: &str, device: u64) -> Value {
    json!({"id": id(n), "name": name, "full": full, "device": id(device), "short": device == 9, "https": device == 9})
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
            "relay": null, "relay_host": null, "lan_room": null, "find_lan_games": false, "rooms": rooms, "hosting": []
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
            admin: matches!(scenario, "admin" | "friends" | "declined"),
            declines: scenario == "declined",
            here,
            problem,
            next: None,
            devices,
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
            Request::CreateRoom { name } => {
                if !self.admin {
                    return Err("not_allowed");
                }
                let mut me = member(0, "", true);
                me["name"] = self.state["me"]["name"].clone();
                let new = room(self.ticks + 50, &name, "owner", vec![me]);
                let id = new["id"].clone();
                self.state["rooms"].as_array_mut().unwrap().push(new);
                self.spread();
                return Ok(
                    json!({"room": id, "backup": "7Q2MX-K9R4T-0VBNC-E5WHZ-3JYPD-8GSAF-M1XK6-TR2V9-C4NQH-W7E0B-ZJ5"}),
                );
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
                    json!({"link": format!("https://alan.example.workers.dev/i#{}", code_for(&room)), "expires": expires}),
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
            Request::SetSite {
                room,
                name,
                device,
                short,
            } => {
                let site = id(7000 + self.ticks);
                let room = self.room(&room)?;
                let full = match short {
                    true => format!("{name}.alan"),
                    false => format!("{name}.{}.alan", room["name"].as_str().unwrap()),
                };
                let new = json!({"id": site, "name": name, "full": full, "device": device, "short": short, "https": false});
                room["sites"].as_array_mut().unwrap().push(new);
                return Ok(json!({"site": site}));
            }
            Request::RemoveSite { room, site } => {
                let sites = self.room(&room)?["sites"].as_array_mut().unwrap();
                sites.retain(|other| other["id"] != site.as_str());
            }
            Request::RelayHost { on, url } => self.state["relay_host"] = json!({"on": on, "url": url}),
            Request::AdminOverview {} | Request::AdminCreators { .. } | Request::AdminBan { .. } => {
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

    /// Codes that end in 1, 2, 3 play invites that are used, expired and unknown.
    fn join(&mut self, code: &str) -> Answer {
        match code.chars().last() {
            Some('1') => return Err("used"),
            Some('2') => return Err("expired"),
            Some('3') => return Err("not_found"),
            _ => {}
        }
        let mut me = member(0, "", false);
        me["name"] = self.state["me"]["name"].clone();
        let new = room(
            77,
            "summer-house",
            "member",
            vec![me, member(40, "Mihai", true), member(41, "Elena", false)],
        );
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
        if self.declines && !matches!(request, Request::AdminOverview {}) {
            return Err("not_changed");
        }
        match request {
            Request::AdminCreators { device, allowed } => set(&mut self.devices, device, "creator", allowed)?,
            Request::AdminBan { device, banned } => set(&mut self.devices, device, "banned", banned)?,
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
                return Ok(json!({"rooms": rooms, "devices": self.devices}));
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
        site(4002, "mygame", "mygame.alan", 9)
    ]);
    let label = if scenario == "hostile" {
        "\u{202e}<b>gnp.exe</b>"
    } else {
        "OpenTTD"
    };
    treehouse["hosted"] = json!([
        {"id": id(4101), "label": label, "by": id(2), "ports": [{"proto": "tcp", "port": 3979}, {"proto": "udp", "port": 3979}]},
        {"id": id(4102), "label": "MyGame", "by": id(9), "ports": [{"proto": "tcp", "port": 443}, {"proto": "tcp", "port": 11100}]}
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
    home["sites"] = json!([site(4003, "books", "books.alan", 9)]);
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

/// An invite code as in the contract, with a room, and keys and a checksum that lead nowhere.
fn code_for(room: &str) -> String {
    let mut bytes = vec![3u8];
    bytes.extend(
        (0..64)
            .step_by(2)
            .map(|i| u8::from_str_radix(&room[i..i + 2], 16).unwrap()),
    );
    bytes.extend((0..64).map(|i| (i * 37 + 11) as u8));
    bytes.extend(b"alan.example.workers.dev\x0b\x30");
    let (mut code, mut bits, mut count) = (String::new(), 0u32, 0);
    for byte in bytes {
        bits = bits << 8 | u32::from(byte);
        count += 8;
        while count >= 5 {
            count -= 5;
            code.push(b"0123456789ABCDEFGHJKMNPQRSTVWXYZ"[(bits >> count & 31) as usize] as char);
        }
    }
    code.push(b"0123456789ABCDEFGHJKMNPQRSTVWXYZ"[(bits << (5 - count) & 31) as usize] as char);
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
