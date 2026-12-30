# Alan: contract between the parts

`PLAN.md` says what is built and why. This file fixes the interfaces, so that the parts can be built separately. Whoever
needs a change here says so in their report; nobody changes a format silently.

## Layout and owners

    crates/core/     alan-core: documents, room state, packet filter, name answers. No I/O, no clock, no async
    crates/net/      alan-net: iroh node, sync, relays, adapter, control client, daemon library, `alan` command line
    crates/pki/      alan-pki: certificate authority tool
    service/         Windows service around alan-net
    app/             Tauri window
    gateway/         container files
    worker/          Cloudflare Worker "control"
    harness/         tests with several containers
    prototype/       the working prototype: source of code and tests, not changed any more

## Keys and envelopes

All keys are Ed25519. Ids and public keys are 64 lower-case hex digits everywhere (JSON, URLs, files).

A signed document is JSON: `{"type": T, "payload": B, "by": K, "sig": S}`. `B` is standard base64 of the payload's exact
JSON bytes, `K` the signer's public key, `S` 128 hex digits. The signature covers `"alan/v1/" + T + "\0"` followed by the
decoded payload bytes. Check the signature before parsing the payload. Unknown fields and unknown types are refused.
A document is at most 256 KiB. Times are Unix seconds. Verification must reject small-order and non-canonical keys
(`verify_strict` in ed25519-dalek).

Shared test vectors: `crates/core/tests/vectors.json`, written by the core agent, read by the Worker's tests.

## Documents

| Type | Signed by | Payload |
|---|---|---|
| `registry` | Alan key | `version`, `creators: [device id]`, `banned: [device id]`, `names: {"mygame": {"id": device id, "room": room id}}` |
| `room` | room key | `room` (its public key = room id), `version`, `created_by` (device id) |
| `rules` | room key | `room`, `version`, `name`, `admins: [device id]`, `invite`, `remove`, `names_by` (`invite`: `owner`, `admins` or `members`; the other two: `owner` or `admins`), `relays: [url]` |
| `members` | room key or an admin of the current rules | `room`, `version`, `rules` (version of the rules it was made under), `expires`, `members: [{id, name, ip, ip_sig, only?}]`, `removed: [device id]`, `closed_invites: [invite key]`, `names: {"minecraft": {"id": device id}}` |
| `invite` | room key, or whoever the rules allow to invite | `room`, `invite` (public key), `expires`, `label` |
| `join` | the invite's key | `room`, `invite`, `id`, `name`, `ip`, `ip_sig`, `device_sig` |

- Names of rooms and of entries in `names`: 1 to 32 of `a-z 0-9 -`, not starting or ending with `-`. Display names: 1 to 32
  characters, no control or text-direction characters.
- `ip` is in `10.213.0.0/16`, and not `x.x.0.*`, `x.x.255.*`, or a last part of 0 or 255. `10.213.0.53` is the name server.
- `only` lists device ids: the only members that this one talks to. Either side's list can forbid.
- `machine: true` (optional, in a member and in `join`) marks a server or the like, so that the window tells it from people. It
  gives and takes no rights. Gateways join with it; later, whoever may sign the member list can change it.
- `members.expires` is at most 31 days ahead. The app renews at half time, if this device may sign.

- `device_sig` is the joining device's signature over `"alan/v1/joining\0"`, the 32 bytes of the room id, of the invite key and of
  the device id, and the 4 bytes of the address. Nobody can enter another device.
- `ip_sig` is the *address key*'s signature over `"alan/v1/address\0"`, the 32 bytes of the device id and the 4 bytes of the
  address. The Worker holds that key as a secret and hands the signature out at registration; its public half is built into the
  app, next to the Alan key's. A document with a wrong or missing `ip_sig` is refused as a whole, by devices and Worker alike. The key
  decides about addresses only, never about membership.
- A `members` whose `rules` is newer than the known rules waits until those rules arrive; one whose `rules` is lower than those
  of the current list is refused.
- An invite signed by a plain member lasts at most 72 hours, because only an admin can close it for everybody.
- A version is never higher than the current Unix time. The room key may skip versions.

**Current state of a room** (one function in core, used by app and gateway; the Worker applies the same rules):
- The highest `version` of `rules` and of `members` wins. Lower ones are refused, for ever: the newest seen version is
  kept per room. The same version with other content is refused.
- `members` is checked against the current rules at the moment it is accepted. If a new `rules` removes an admin, documents
  that this admin signed earlier stay valid until replaced; new ones are refused.
- An admin cannot remove the room's creator device or another admin; only the room key can.
- A `join` counts when its invite is valid (its signer may invite now, not expired at the time it is first seen), the
  invite is not in `closed_invites`, the device is not in `removed`, and the room has at most 250 members. One join
  per invite: the first one seen. Admin apps turn joins into `members` entries and add the invite to `closed_invites`.
- Somebody removed can come back only through a new `members` that no longer has them in `removed`.
- A room is dead when `members` has expired: nobody is allowed.
- A device in `registry.banned` is allowed nowhere.
- An admin's `members` that skips versions is held, not applied, until the Worker or the versions in between confirm it.
  The room key may skip. The first list of a room is held in the same way if an admin signed it.
- Closed invites leave `closed_invites` when the invite itself has expired; one cancelled with a join pending stays 31 days longer. No limit on a list ever prevents a removal.
- An address belongs to the first device id seen with it, over all rooms; removal from every room frees it. A document that gives it to another id is
  accepted, but that entry is ignored and reported.
- Only the hosting decides who reaches a hosted port: what its program sends, also as a broadcast, opens no way back. The same
  goes for a port that is no longer hosted, until its program was silent for 120 s.

## Permission between two devices

A may talk to B if a room exists that is alive, that both are current members of, that is switched on at this device, and in
which neither `only` list forbids it. Each side decides for itself; both must agree for traffic to flow.

- One adapter, one address, netmask /16. Traffic is never forwarded.
- `hosted` ports belong to a room: `{room, proto, port, expires?}`. A new incoming flow is allowed if the peer is
  permitted through that room and the port is hosted there.
- One room is the *LAN room*. Broadcasts and allowed multicast go to its members only, and are accepted only from peers
  permitted through the room where the port is hosted. None is chosen by default if several rooms are on.
- Everything else as in `prototype/SPEC.md`, "Security rules", including the answers to a broadcast.
- Multicast: only `224.0.2.60:4445` (Minecraft). Receiving it is allowed only while the LAN room is set and the user has
  switched "find LAN games" on, which also lets the app accept broadcasts to ports that games announce on (list in core).

## Between devices

ALPN `alan/2`. Before any packet, each side opens one stream and sends a hello: protocol version, and the ids of the rooms
that it believes both share. Then documents of these rooms (never of others) in length-prefixed frames, and again when they
change. Limits on size, count and rate. Packets travel as QUIC datagrams once both sides permit each other.
A device that is not permitted is disconnected with code 403, except while it presents a valid `join`.

The protocol version is 2 since the frame `{"relay": url|null}`: the relay at which the sender can be reached, told only if it
is in the rules of a room that both share. iroh cannot move an open connection to another relay, and dials a device only through
the relay in use while it is connected to it. So a connection that has been relayed for 5 s elsewhere than at an owner's relay
that both can use is closed with code 2 and dialled again at once through that relay: by the lower id, or by the only one that
is not at home there. Never while it is direct, and not again for 1 minute, then 2, up to 15. Without an owner's relay, each
returns to the nearest public one, and connections follow after their timeout (15 s).

A relay that a device runs serves only the members of rooms whose key is on that device; `alan relay` serves those of all its
rooms. Who is removed is put out at once. Strangers get a place at the door for seconds only (512, of these 128 per source).

## Control service (Worker)

Base address from configuration (`control` in the app's config). JSON over HTTPS.

Every request except `GET /v1/health` is signed by the device key, in headers: `Alan-Id`, `Alan-Time` (Unix seconds, at most
120 s off), `Alan-Nonce` (32 hex digits, single use), `Alan-Sig` over
`"alan/v1/request\0" + METHOD + "\n" + PATH_WITH_QUERY + "\n" + time + "\n" + nonce + "\n" + hex(sha256(body))`.

| Request | Does | Answer |
|---|---|---|
| `POST /v1/device` `{version, invite?}` | Registers the device, or finds it. A device that is not yet known needs `invite: {room, invite, proof}` for a stored, valid and unused invite, or must be in `ADMIN_IDS` | `{ip, ip_sig}`; the same address every time. An address that was signed once is never given to another device |
| `GET /v1/registry` | | the `registry` envelope or 404 |
| `PUT /v1/registry` | Stores a newer one, signed by the Alan key | 204, 409 if not newer |
| `POST /v1/rooms` `{room, rules, members}` (envelopes) | Creates a room; the caller must be a creator and `created_by` | 201 |
| `GET /v1/rooms/<id>` | Members only | `{room, rules, members, invites: [], joins: []}` |
| `PUT /v1/rooms/<id>/rules`, `/members` | Stores any higher version signed by the room key, or exactly the next one signed by an admin | 204, 409 with the current envelope |
| `POST /v1/rooms/<id>/invites` | Stores an `invite` envelope | 201 |
| `DELETE /v1/rooms/<id>/invites/<invite>` | By whoever may invite | 204 |
| `POST /v1/join` `{join}` | Accepts the first join for an invite. The caller is the joining device; `ip` must be its own | as `GET /v1/rooms/<id>` |
| `PUT /v1/rooms/<id>/room` | Stores a newer `room` document (another creator device, who is a member, allowed to create rooms and below the limit of rooms) | 204, 409 |
| `DELETE /v1/rooms/<id>` | Room creator's device or Alan key holder | 204 |
| `GET /v1/admin/rooms`, `/v1/admin/devices` | Alan admin: a device listed in the Worker's setting `ADMIN_IDS` | overview, last seen, app version |
| `GET /v1/live` (WebSocket, signed in the same way) | Sends `{"rooms": [id]}`; receives changes | see below |

`proof` is the invite key's signature over `"alan/v1/device\0"` followed by the device id's 32 bytes. An invite is used up by
`POST /v1/join`, not by registering; one invite registers at most 3 devices.

A `members` that is refused with `bad_request` may carry `ids: [device id]`: the entries that are unknown here or have a wrong
address. Joining again with another invite returns the room and does not use up that invite.

Bodies of `PUT` and of `POST .../invites` are the bare envelope. A 409 carries the stored one as `current`. A `members` made under
rules that the Worker does not have yet gets the stored rules as `current` (see its `type`): send the rules first, then the
list again. After a 409 an admin's app builds its list again on top of `current`. The registry is
shown only to devices in a room, creators and admins. New entries must carry the address that the Worker gave that device.
A deleted room's id is never used again. Status 503 with `limit` also stands for a used-up quota: clients wait and go on
with what they have.

The client registers first. It sends `{"rooms"}` on the live socket and then fetches the rooms, so that no change is
missed; it repeats both after joining, and sends the text `ping` once a minute. `closed` means deleted, removed or never a
member. Deleting an invite stops the Worker only, so the app also puts it into `closed_invites` when the user cancels it.
All durable state lives in one Durable Object.

Live messages from the server: `{"kind":"room","room":id,"doc":envelope}`, `{"kind":"join",...}`, `{"kind":"invite",...}`,
`{"kind":"online","room":id,"ids":[...]}`, `{"kind":"registry","doc":envelope}`, `{"kind":"closed","room":id}`.

Errors: `{"error": code, "message": text}` with codes `bad_request`, `bad_signature`, `clock`, `replay`, `not_allowed`,
`not_found`, `conflict`, `used`, `expired`, `limit`. The Worker never needs to be trusted: every client checks every document
again.

**Invite link:** `https://<control host>/i#<code>`. The code is base32 (Crockford, groups of 5, case-insensitive) of: 1 byte
version, 32 bytes room id, 32 bytes invite private key, 2 bytes checksum. It stands behind `#`, so no server sees it. The page
at `/i` explains how to get the app, and opens `alan://join#<code>`. The app also takes the pasted code or link.

## Service pipe

Windows: `\\.\pipe\alan`, access for the user who sits at the PC now, SYSTEM and Administrators, never over the network. The
user may read and write but not add an end to the pipe; the client checks that its owner is SYSTEM or the administrators. Linux: `/run/alan.sock`. One JSON object per line; requests at most 64 KiB, answers and events at most 1 MiB.
Requests `{"id": n, "do": NAME, ...}`, answers `{"id": n, "ok": true, ...}` or `{"id": n, "ok": false, "error": code, "message"}`.
Events `{"event": NAME, ...}`. The connection that sent `on` owns the network: when it closes, the service switches off.

| `do` | Fields | Meaning |
|---|---|---|
| `hello` | `protocol: 1` | answer: `version`, `admin: bool`, `state`; the device's id is `state.me.id` |
| `on`, `off` | | power |
| `set_name` | `name` | own display name |
| `join` | `code` | invite link or code |
| `leave` | `room` | |
| `switch_room` | `room`, `on` | |
| `lan_room` | `room` or null | |
| `host` | `room`, `ports: [{proto, port}]`, `label` | |
| `unhost` | `label` | |
| `create_room` | `name` | answer: `room`, `backup` (the room key's backup code, shown once) |
| `rules` | `room`, changed fields | |
| `invite` | `room`, `label`, `hours` | answer: `link` |
| `remove_member` | `room`, `device` | `id` is always the request number, `device` a device id |
| `set_only` | `room`, `device`, `only` or null | |
| `set_machine` | `room`, `device`, `machine: bool` | |
| `set_name_entry` | `room`, `name`, `device` or null | |
| `find_lan_games` | `on` | |
| `cancel_invite` | `room`, `invite` | deletes it at the Worker and, as admin, puts it into `closed_invites` |
| `delete_room` | `room` | |
| `relay_host` | `on`, `url` | runs a relay here, offered in the rules of own rooms |
| `admin_overview` | | answer: `rooms`, `devices`, `names`; shapes in `app/src/model.ts`. All `admin_...` only with the Alan key present; the three that change something only from a client with elevated admin rights, else `needs_admin` |
| `admin_creators` | `device`, `allowed` | |
| `admin_ban` | `device`, `banned` | |
| `admin_names` | `name`, `device` or null, `room` or null | |

The `state` event carries everything the window shows, whenever something changes and at most twice a second:

    {"event":"state","power":"off|starting|on|stopping","problem":null|{"code","message"},
     "me":{"id","name","ip"},"relay":{"host","own":bool}|null,"lan_room":id|null,"find_lan_games":bool,
     "rooms":[{"id","name","on":bool,"dead":bool,"expires","role":"owner|admin|member",
       "may":{"invite":bool,"remove":bool,"names":bool,"rules":bool},
       "members":[{"id","name","ip","online":bool,"path":"direct|relayed|none","rtt_ms":null|n,"admin":bool}],
       "names":[{"name","full","id","https":bool}],
       "hosted":[{"label","by","ports"}]}],
     "hosting":[{"label","room","ports"}]}

`me.ip` is null before the first registration. `state` also has `relay_host: {on, url}`; a room has `rules` (its current
rules) and, where `may.invite`, `invites: [{invite, label, expires, mine}]`; a member has `only`,
`owner` (true for the device in `created_by`) and `machine` (a server or the like instead of somebody's PC). App and service must have
the same version, else the window does not connect. The pipe's owner may be SYSTEM or the Administrators group.

Problem codes: `no_internet`, `control_down`, `range_in_use`, `adapter_failed`, `clock_wrong`, `update_needed`,
`identity_damaged`, `name_lookup_bypassed`, `port_in_use` (a fixed UDP port is still taken after 10 s; Alan is off then).

## Windows service

`alan-service.exe`, started on demand by the app, ends 10 s after its last client and when another user becomes active. State in
`ProgramData\Alan\<SID>`, for SYSTEM and administrators only: each Windows account has its own identity. A folder that somebody
else made is moved aside unread; one of ours that was opened to others is refused. Keys are encrypted with DPAPI for SYSTEM. The
owner's `alan.key` is put into that folder as a plain file by an administrator and encrypted at the first start.

It is two processes of the same program:

| | Part with rights | Internet part |
|---|---|---|
| Runs as | SYSTEM | LocalService without privileges, low integrity, only the groups Everyone, Users and Restricted; in a job that ends with the first part and allows no other program, on an empty desktop of its own (`sandbox.rs`) |
| Does | the adapter, the name rule, the firewall, files and keys, the pipe `alan` and who there is an administrator | rooms, friends, relays, the control service, the name server's answers |
| Has | the Alan key and the keys of rooms | the device key, in memory only: iroh needs it to connect |

They talk over pipes that the internet part inherits; it has no name to open. It can ask for what the enum `Ask` in `guard.rs` lists.
The part with rights checks each request again, because the other part may have been taken over:
- A room's key signs only correct documents of that room. While the internet part runs, it can ask for those at any time.
- The Alan key signs a change of the registry only within 60 seconds after an administrator asked for exactly that one at the pipe.
- Packets enter Windows only from 10.213.0.0/16 and only to this device's address, multicast or broadcast.
- Never-open ports stay closed, for hosted games and for a relay.
- What it logs is marked `[internet]`, and limited to 1 MiB for each run.

The backup code of a new room passes through the internet part once, when the room is made. If either part ends, the other does too.

While on, and never otherwise: one name rule (NRPT, own id, gone after a restart of Windows) and firewall rules in the group
`Alan` on our adapter only: a block for the never-open ports, and one permission per hosted port from `10.213.0.0/16`. A crash
makes Windows start the service once more, which cleans up. One more rule of the group is not tied to the adapter, and exists
only while a relay listens here: `Alan: relay TCP <port>`, incoming, from anywhere, for `alan-service.exe` and this port only.

The adapter belongs to the whole PC: while Alan is on, programs of every Windows user on it can use the network. An elevated
client counts as one only if it opened the pipe with SECURITY_IDENTIFICATION and static tracking.

## Names

A name server answers inside the adapter at `10.213.0.53`, UDP and TCP port 53, for `.alan` only:
- `<entry>.<room>.alan` from the `names` of a room that is on. Two rooms of the same name: the one joined first wins.
- `<short>.alan` from `registry.names`, if the device is permitted through that room. `<room>` names never shadow these.
- `A` records only, TTL 30. Everything else under `.alan`: NXDOMAIN, or no data for other types. Other domains: REFUSED.

## Certificates

`alan-pki` creates a root (ECDSA P-256, 10 years) and an intermediate (2 years, path length 0). Both carry critical name
constraints: DNS `alan` only, no IP addresses, email and URI names only at the reserved domain `invalid` (a name type that is
not mentioned would be unrestricted). Both are for servers only. It issues server certificates of 90 days for
`<short>.alan` and `<entry>.<room>.alan` and nothing else. `server.pem` holds key, certificate and intermediate, so a
renewal is one replaced file; mount its folder, not the file. The root key is written once to a file that the user moves to
a password manager.

There is no revocation: if the root or intermediate key is stolen, the installer and updater must be able to add a new
root and remove the old one.

## Rules for every agent

- Work only in the folders you own under `C:\src\alan`. Everything else is read-only for you, other projects too.
- No commits, pushes, publishing or deploying. No sign-ins. No AI attribution anywhere.
- No admin rights, and no change to Windows' network, services, certificates, registry or startup. Such tests come later,
  with the user.
- Docker names start with `alan-<your part>-`; remove them when done. Never touch other containers.
- Build with your own target folder: `CARGO_TARGET_DIR=C:/src/alan/target/<your part>`.
- Never print a secret key. Test keys live in ignored folders.
- Small, readable code with few comments. Tests for each rule here that concerns your part, also for what must be refused.
- Commands end within about two minutes; longer ones run in the background.
- Report under 500 words: what was run and seen, what failed, what is untested, and each deviation from this file.
