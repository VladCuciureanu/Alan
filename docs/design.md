# Alan: contract between the parts

This file fixes the interfaces between the parts. Whoever changes a format changes it here as well.

## Layout

    crates/core/     alan-core: documents, room state, packet filter, name answers. No I/O, no clock, no async
    crates/net/      alan-net: iroh node, sync, relays, adapter, client of the front desk, daemon library, `alan` command line
    crates/pki/      alan-pki: the certificate authority that every Alan has of his own
    service/         Windows service around alan-net
    app/             Tauri window
    gateway/         container files
    front-desk/      the front desk, a Cloudflare Worker. Its deployment and its object keep the old name "control"
    tests/           tests with several containers

## Keys and envelopes

All keys are Ed25519. Ids and public keys are 64 lower-case hex digits everywhere (JSON, URLs, files).

A signed document is JSON: `{"type": T, "payload": B, "by": K, "sig": S}`. `B` is standard base64 of the payload's exact
JSON bytes, `K` the signer's public key, `S` 128 hex digits. The signature covers `"alan/v1/" + T + "\0"` followed by the
decoded payload bytes. Check the signature before parsing the payload. The envelope itself never changes: unknown fields in it are
refused. A document is at most 256 KiB. Times are Unix seconds. Verification must reject small-order and non-canonical keys
(`verify_strict` in ed25519-dalek).

Shared test vectors: `crates/core/tests/vectors.json`, written by the tests of `crates/core` and read by the Worker's.

## Format and later additions

This is format 3. The number stands in every document (`format`), in the hello between devices, and in what an Alan and a front desk
say to each other first.

- **A lower number** is refused. Nothing older exists any more: rooms from before 2027 are made anew.
- **A higher number** is refused with `newer_format`, and Alan tells the user "Please update Alan". The number rises only for
  something that an older Alan must not ignore, such as anything that takes a right away.
- **An unknown field** is ignored by whoever checks, in documents and in all messages. Everything known is checked as before, and
  the text of a payload stays strict: no name twice in one object, no numbers but whole ones from 0 to 2^53-1, no half
  characters. Whoever makes the next version of a document carries over the fields that he does not know, for the room and for each
  member.
- Unknown messages between devices, and unknown types of documents, are skipped and do not end a connection.

## Documents

All have `format`. **Sealed** fields are texts that only the members of the room can read; see "What the front desk cannot read".

| Type | Signed by | Payload |
|---|---|---|
| `room` | room key | `room` (its public key = room id), `version`, `created_by` (device id) |
| `rules` | room key | `room`, `version`, `admins: [device id]`, `invite`, `remove`, `names_by` (`invite`: `owner`, `admins` or `members`; the other two: `owner` or `admins`), `about`: sealed `{name, relays: [url]}` |
| `members` | room key or an admin of the current rules | `room`, `version`, `rules` (version of the rules it was made under), `expires`, `secret`, `room_lock`, `older?`: sealed, `members: [{id, name: sealed, ip_n, lock, only?, machine?}]`, `removed: [device id]`, `closed_invites: [invite key]`, `sites?`: sealed `[{id: uuid, name, device, short?}]` |
| `invite` | room key, or whoever the rules allow to invite | `room`, `invite` (public key), `expires`, `secret`, `lock`, `label?`: sealed text |
| `join` | the invite's key | `room`, `invite`, `id`, `name`: sealed, `device_sig`, `machine?` |
| `registry` | owner key of the front desk | `version`, `owners`, `creators`, `no_creators` and `banned`, each `[device id]`, and `invites_let_in: bool` (missing: yes). Only between the owners and the front desk; no room knows it |
| `pass` | owner key of the front desk | `pass`, `uses`, `expires`, `create: bool`. See "Joining a front desk" |

- Names of rooms and sites: 1 to 32 of `a-z 0-9 -`, not starting or ending with `-`. Display names: 1 to 32
  characters, no control or text-direction characters.
- `ip_n` (0 to 255) says which of the member's addresses counts in this room; see "Addresses".
- `only` lists device ids: the only members that this one talks to. Either side's list can forbid.
- `machine: true` (optional, in a member and in `join`) marks a server or the like, so that the window tells it from people. It
  gives and takes no rights. Gateways join with it; later, whoever may sign the member list can change it.
- `members.expires` is at most 31 days ahead. The app renews at half time, if this device may sign.
- `device_sig` is the joining device's signature over `"alan/v1/joining\0"`, the 32 bytes of the room id, of the invite key and of
  the device id. Nobody can enter another device.
- A `members` whose `rules` is newer than the known rules waits until those rules arrive; one whose `rules` is lower than those
  of the current list is refused.
- An invite signed by a plain member lasts at most 72 hours, because only an admin can close it for everybody.
- A version is never higher than the current Unix time. The room key may skip versions.

## What the front desk cannot read

It sees ids, which devices share a room, who may sign, versions, expiry, address numbers, and who is connected. It does not see the names of
rooms, people, games and sites, the labels of invites, a room's own relays, or at which relay somebody is.

**The room's secret** is 32 random bytes. `secret` names it: SHA-256 over `"alan/v3/secret\0"`, the room id and the secret. So whoever gets a
secret checks that it is the one that everybody has.

**A lock** is the secret for one key, standard base64 of the 32-byte encapsulated key and 48 bytes of HPKE (RFC 9180, base mode,
DHKEM(X25519, HKDF-SHA256), HKDF-SHA256, AES-256-GCM, one message). `info` is `"alan/v3/lock\0"`, the room id and `secret`; `aad` is the id
that it is for. An id is an Ed25519 key, and becomes an X25519 key in the usual way (`crypto_sign_ed25519_pk_to_curve25519`
in libsodium). Locks are in the member list for each member and for the room key (`room_lock`: the backup code is enough to read a room again),
and in each invite for the invite's own key. So the part of a link behind `#` leads to the first secret, and no server sees that part.

**Sealed** is standard base64 of: the first 8 bytes of `secret`, a version (8 bytes, big-endian), a random nonce (12), and AES-256-GCM of
the content under the room's secret. The content is JSON, filled up with spaces to a multiple of 32 bytes, so that its length says little.
The additional data is `"alan/v3/sealed\0" + KIND + "\0"`, the room id, the id of whom it is about (else 32 zero bytes), the full `secret`,
and the version. A text moved to another room, field, person or version does not open.

| KIND | About | Version |
|---|---|---|
| `rules/about` | | of the rules it was made for |
| `members/name` | the member | of the list it was made for |
| `members/sites`, `members/older` | | of the list it was made for |
| `invite/label` | the invite's key | 0 |
| `join/name` | the device | 0 |
| `relay` | the device | Unix time |

A sealed text stays as it is in later documents until somebody changes the content; then its version is lower than that of the document,
and never higher. So everybody, also the front desk, sees whether an admin touched a name that he may not touch, without reading it.

**A new secret.** A list that removes somebody, or that turns away somebody who had joined, names a secret that no list had before, locked for all who
stay. A next version in which a member is missing, or that adds to `removed`, is refused without one. `older` holds the former secrets, sealed with the new one, as far as something is still sealed
with them; so nothing else has to be written again, and new members can read everything that counts.

**Somebody who was removed** can still read what was sealed before: the names of the room, its people, sites and relays as they were on that day. The front desk
and the friends give them no later list. Even with one, from somewhere else, they would see ids and who came or went, and names that did not change
since, but no new name, relay or site. Whoever still holds a link to an open invite can come in again with another device, as with any link: cancel it too.

**Nobody refuses a document for what is sealed in it**, because the front desk could not, and the two would part ways. Each Alan checks what he opened: a
name with wrong characters or a wrong length, a relay that is no address, or a text that does not open counts as absent. In place of a person's name stand the first
8 digits of the id; a room without one is called `room`. This is also what a newcomer sees who joined with an invite from before a removal,
until an admin's Alan has written them into the list.

**Ids decide, names are labels.** People, rooms and sites with equal names are shown as "map" and "map (2)", in domain names as `map` and `map-2`: people and
sites in the order of the signed list, who only joined after them, rooms in the order in which this device got them. So nobody takes a
name away by coming later. Somebody whose name only looks like another one is marked. A site, and each thing that somebody hosts, has a UUID, which it keeps when its
name changes.

Accepted risk: an admin who means harm can lock nonsense for somebody, who then sees ids instead of names. Rights do not depend on names.

**Current state of a room** (one function in core, used by app and gateway; the front desk applies the same rules):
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
- A device that a front desk blocks gets nothing from it and cannot join. Friends are not told; to keep it out of a room, remove it there.
- An admin gives a name to newcomers and to himself only; the room key to everybody. Where `names_by` is `owner`, an admin's list carries `sites` over unchanged.
- An admin's `members` that skips versions is held, not applied, until the front desk or the versions in between confirm it.
  The room key may skip. The first list of a room is held in the same way if an admin signed it.
- Closed invites leave `closed_invites` when the invite itself has expired; one cancelled with a join pending stays 31 days longer. No limit on a list ever prevents a removal.
- Only the hosting decides who reaches a hosted port: what its program sends, also as a broadcast, opens no way back. The same
  goes for a port that is no longer hosted, until its program was silent for 120 s.

## Addresses

Nobody gives out addresses: they follow from the device's key (`crates/core/src/addresses.rs`, checked by the vectors). A
device has 256. Number `n` is SHA-256 over `"alan/v1/address\0"`, the 32 bytes of the device id and the byte `n`; the first four
bytes, big-endian, modulo 254 * 254 give `10.213.(1 + x / 254).(1 + x % 254)`. So `x.x.0.*`, `x.x.255.*` and a last part of
0 or 255 never occur, and `10.213.0.53` is free for the name server. Number 0 is the *home address*.

**In one room.** The signed list says for each member which number counts. Whoever writes a newcomer into the list takes the
first number whose address no member has. A list with one address twice is refused, and so is the next version of a list that changes
the number of somebody who stays, whoever signed it. So the newcomer gives way, never a member. When two join at once,
or two admins write at once, the list that wins decides for all. A join names no address; until the list has it, each device
shows the newcomer under a provisional one.

**On one device.** Its own address is always its home address, so the adapter never changes. For everybody else it keeps a table,
stored in `rooms.json`: whoever is known first keeps the address, until they are in no room here any more. A newcomer whose address
is taken, by a friend from another room or by this device, is shown under the next one of their own that is free, and the log says so.
An attacker can make a key with a wanted address in a moment, and gains nothing but another address for themselves.

**Between two devices** packets always carry the home addresses of both. `Filter::leave` and `Filter::enter` are the one place that
translates: only the friend's address, just before a packet goes out and just after one came in. A packet whose source is not the home
address of the device that the connection belongs to is dropped before anything else looks at it. All else, i.e. filter, names, window and
hosted ports, knows only the addresses of the table. `readdress.rs` corrects the checksums of IPv4, TCP and UDP, also for fragments,
and the packet quoted in an ICMP error; such errors are still dropped by the filter, as before.

Limits: others may see this device under another address than its window shows, so tell friends a name, not an address. A
program that writes addresses into its own data is not translated.

## Permission between two devices

A may talk to B if a room exists that is alive, that both are current members of, that is switched on at this device, and in
which neither `only` list forbids it. Each side decides for itself; both must agree for traffic to flow.

- One adapter, one address (the home address), netmask /16. Traffic is never forwarded.
- `hosted` ports belong to a room: `{room, proto, port, expires?}`. A new incoming flow is allowed if the peer is
  permitted through that room and the port is hosted there.
- One room is the *LAN room*. Broadcasts and allowed multicast go to its members only, and are accepted only from peers
  permitted through the room where the port is hosted. None is chosen by default if several rooms are on.
- **Answers** to what this device sent are allowed: TCP, UDP and ping, each for a limited time. After a broadcast from port S to port P, answers
  from any member's port P to port S are allowed for 30 seconds.
- **Never open,** even when somebody hosts them: 135, 137 to 139, 445, 3389, 5985 and 5986.
- **Broadcasts that stay on the PC:** those to 137, 138, 1900, 3702, 5353 and 5355.
- **Everything else is dropped:** IPv6, other destinations, unknown protocols, malformed packets, and fragments whose first part was not allowed.
  What one peer can make Alan remember has a limit.
- Multicast: only `224.0.2.60:4445` (Minecraft). Receiving it is allowed only while the LAN room is set and the user has
  switched "find LAN games" on, which also lets the app accept broadcasts to ports that games announce on (list in core).

## Between devices

ALPN `alan/3`. Before any packet, each side opens one stream and sends a hello: `format`, and the ids of the rooms
that it believes both share. Then documents of these rooms (never of others) in length-prefixed frames, and again when they
change. Limits on size, count and rate. Packets travel as QUIC datagrams once both sides permit each other.
A device that is not permitted is disconnected with code 403, except while it presents a valid `join`.

The frame `{"relay": url|null}` tells at which relay the sender can be reached, but only if it
is in the rules of a room that both share. iroh cannot move an open connection to another relay, and dials a device only through
the relay in use while it is connected to it. So a connection that has been relayed for 5 s elsewhere than at an owner's relay
that both can use is closed with code 2 and dialled again at once through that relay: by the lower id, or by the only one that
is not at home there. Never while it is direct, and not again for 1 minute, then 2, up to 15. Without an owner's relay, each
returns to the nearest public one, and connections follow after their timeout (15 s).

**For https:** `{"site": key}` shows the public key of the websites at the sender (SPKI, base64), and `{"certificate": [certificate, ...]}` answers it with a
chain for them, the site's own first (DER, base64). See "Certificates".

A relay that a device runs serves only the members of rooms whose key is on that device; `alan relay` serves those of all its
rooms. Who is removed is put out at once. Strangers get a place at the door for seconds only (512, of these 128 per source).

**Which relay.** Alan looks for the nearest that answers among the room's own; without one, that of the front desk; without that, iroh's free ones.
To reach a friend he takes, in this order: the relay that the friend's own message through the front desk names, those that both could use, and last
iroh's public directory. A relay named by a friend counts only if it is one of the room, one of a front desk used here, or one of iroh's, so that nobody
can make Alan connect to an address of their choice.

## Front desk

The service that keeps the newest signed documents of each room and passes them on; `front-desk/` is one for Cloudflare. It never needs to be trusted: every Alan checks
every document again. A room is at exactly one front desk. One Alan can use several at once, each with a connection of its own; if one does
not answer, the rooms of the others go on, and in its own rooms friends still play, while invites and changes wait.

**Its address and key.** `https://`, a host name and optionally a port, nothing else, and an Ed25519 key that the front desk made itself. Both are in every invite and in
the backup code. The first message proves the key; if it is another one, Alan says so and tells it nothing. Alan stores both with the room, and never takes another
address from anybody.

**No way into the user's network.** An invite is a stranger's text. So Alan refuses addresses with another scheme, with an IP address instead of a name, with a name
of one label or under `localhost`, `local`, `internal`, `lan`, `home.arpa` and `alan`; follows no redirects; uses no proxy; and
connects only to public addresses, checked for each address that the name leads to, right before the connection is made. `http://127.0.0.1:<port>` counts only in
tests: when `--control` names one there.

**One connection.** `GET /v1/live` becomes a WebSocket, and everything goes over it. So a start costs one request, with one room or thirty.

| Path | |
|---|---|
| `GET /v1/live` | the connection |
| `GET /v1/desk` | unsigned: `{format, desk: its key, owned: bool, setup}`, `owned` when it has an owner; before that, `setup` is the public setup key that counts now |
| `GET /v1/health` | unsigned |
| `GET /i` | the page behind a link of any kind |

`GET /v1/live` is signed by the device key, in headers: `Alan-Id`, `Alan-Time` (Unix seconds, at most
120 s off), `Alan-Nonce` (32 hex digits, single use), `Alan-Sig` over
`"alan/v3/request\0" + METHOD + "\n" + HOST + "\n" + PATH_WITH_QUERY + "\n" + time + "\n" + nonce + "\n" + hex(sha256(body))`. `HOST` is that of the address, in small letters and with its port if it names one: so no front desk can pass a login on to another. `Alan-Format` is 3; another one gets status 426 and
`newer_format` or `older_format`. A device that the front desk does not know yet adds `Alan-Invite: <room>.<invite>.<proof>` for a stored, valid and
unused invite, or one of the headers in "Joining a front desk", and is registered with that. More than one is refused. `proof` is the invite key's signature over `"alan/v1/device\0"` and the
32 bytes of the device id. An invite is used up by joining, not by registering; it registers at most 3 devices. For a restore with the backup code,
`<invite>` is the room's id itself and the proof is by the room key.

**First message**, from the front desk: `{"kind":"hello","format":3,"desk":KEY,"sig":S,"relay":url|null,"create":bool,"owner":bool,"invites_let_in":bool}`. `S` signs
`"alan/v3/desk\0"`, the 32 bytes of the device id and the 16 of the nonce. `relay` is its default relay, `create` whether this device may
create rooms, `owner` whether it is in `owners`. Owners may always create rooms.

**Requests** are `{"n": number, "do": NAME, ...}`, answers `{"n": number, "ok": true, ...}` or `{"n": number, "ok": false, "error": code, "message": text}`.
An answer can come after that of a later request.

| `do` | Fields | Does |
|---|---|---|
| `rooms` | `version` (of the app), `have: {room id: {room, rules, members, open}}` | Follows exactly these rooms from now on. `have` holds the versions known here, 0 for none. Answer: `rooms: {room id: {docs, open} or null}`, with only the documents that are newer; `null` for a room that this device is not in |
| `put` | `doc` | Stores a newer `room`, `rules`, `members` or `invite`: any higher version signed by the room key, or exactly the next list signed by an admin |
| `create` | `room`, `rules`, `members` (documents) | Creates a room and follows it; the caller is `created_by` and may create rooms |
| `invite` | `room`, `invite`, `proof` | Answer: `doc`, the invite, for whoever has its key: with its `lock` the newcomer seals his name for the join. `docs`, all of the room, if the caller is a member already and the invite is gone |
| `join` | `doc` | Takes the first join for an invite, from the joining device. Answer: `docs`, all of the room, which is followed from then on |
| `uninvite` | `room`, `invite` | By whoever may invite |
| `delete` | `room` | By the device in `created_by`, or the front desk's owner |
| `restore` | `room`, `proof` | Answer: `docs` of the room, for whoever has its key: `proof` is the room key's signature over `"alan/v3/restore\0"` and the 32 bytes of the device id. Until it ends, this connection may `put` `room`, `rules` and `members` of the room without being a member, so it can write itself into the list |
| `relay` | `at: {room id: sealed url}` | Where this device can be reached |
| `registry`, `set_registry` | `doc` | Owner only: the registry |
| `overview` | | Owner only: rooms, with `members` and `joins` as plain lists of ids, and devices, with `create`; also `registry` and `passes` as in the requests of these names, so that the owner’s page costs one request |

`open` is 64 hex digits for the invites and joins that are open: SHA-256 over `"alan/v3/open\0"` and, for each invite in the order of its id, the 32 bytes of the invite and
the 32 of the device that joined with it (zeros without one). If it is equal on both sides, none is sent; else all of them, and `open: true` says so.

**News** from the front desk: `{"kind":"doc","room":id,"doc":document}`, `{"kind":"online","room":id,"at":{device id: sealed url or null}}` with everybody who is connected,
`{"kind":"closed","room":id}`: deleted, removed or never a member, and `{"kind":"rights","create":bool,"owner":bool,"invites_let_in":bool}` when one of them changed.

**Close codes:** 4400 for a bad message or too many (60 a minute, each up to 600 KiB), 4403 blocked, 4408 silent, 4409 replaced by a newer connection of the same device.

**When something does not fit.** `conflict` carries the stored document as `current`; a list made under rules that the front desk does not have yet gets the stored rules (see its `type`):
send the rules first, then the list again. After a conflict an admin's app builds its list again on top of `current`. A list refused with
`bad_request` may carry `ids: [device id]`: the entries that never registered here. Joining again with another invite returns the room and does not use up
that invite. Deleting an invite stops the front desk only, so the app also puts it into `closed_invites` when the user cancels it. New entries must be devices that registered. A deleted
room's id is never used again. `limit` also stands for a used-up quota: clients wait and go on with what they have.

Codes: `bad_request`, `bad_signature`, `clock`, `replay`, `not_allowed`, `not_found`, `conflict`, `used`, `expired`, `limit`, `newer_format`, `older_format`, `pass_needed`.

**Sign of life.** Every 50 seconds Alan sends a ping of the WebSocket protocol, which Cloudflare answers without waking the object and does not
charge. That tells Alan that the line works, and keeps routers from closing it. The front desk cannot see those, so every five minutes the text `ping` follows, answered with `pong`
without waking it either; 20 of these at most count as one request, about 15 a day for a PC that is always on. Who was silent for 11 minutes is
closed at the next look, every five minutes. So a PC that vanished counts as connected for at most 16 minutes there; its friends notice it themselves within seconds.

**What it stores:** the documents, of each device its key, when it was first and last seen, the version of its app, the last nonces and what the daily limits need, the registry, and of each pass its terms and the devices that came with it.
Where somebody is stays with the connection. No internet addresses. All durable state lives in one Durable Object.

**Invite link:** `https://<address of the front desk>/i#<code>`. The code is base32 (Crockford, groups of 5, case-insensitive) of: 1 byte kind (3), 32 bytes room
id, 32 bytes invite private key, 32 bytes key of the front desk, its address without `https://`, 2 bytes checksum. It stands behind `#`, so no server sees it. The page
at `/i` explains how to get the app, and opens `alan://join#<code>`. A script in the page reads the kind from the code, so the server does not learn it. The app also takes the pasted
code or link. A link has to lead to the address in its code, else it is refused.

**Backup code:** the same with kind 0x43 and the room's private key, the key of the front desk and its address.

## Joining a front desk

No program and no installer names a front desk. Alan starts without any, and gets one from a code: an invite, a pass, a setup link or a backup code.
`--control` is optional, and only makes a front desk on this PC count, for tests. A gateway needs just its invite.

**The owner.** Each front desk has one *owner key*, made on the PC that sets it up and kept in the vault, one for each front desk. It replaces the Alan
key and the settings `ALAN_KEY` and `ADMIN_IDS` of earlier versions. The registry is signed by it and has: `owners: [device id]`, the devices that count as owner;
`invites_let_in: bool`, whether an invite to a room also lets a new device in (missing: yes); and `no_creators: [device id]`, who may not create rooms
although a pass allows it. All but `invites_let_in` must be there, even if empty. Allowing a device takes it out of `no_creators`, and forbidding it puts it there.
Whether invites let in or not, the key of a room does: whoever has it was let in once.

**A pass** lets devices in that the front desk does not know. It has a key of its own; its id is the public half. The document `pass`, signed by the
owner key, has `pass`, `uses` (1 to 50), `expires` (at most 30 days ahead) and `create: bool`. It says nothing about whom it is for. The front desk
stores it, counts the devices that came with it, and forgets it 30 days after its end. A device counts once, however often it tries. A device that is
known already uses a pass only if it gains the right to create rooms by it, and shows it with `use_pass`. A withdrawn pass is no longer listed, but
remembered as long, so that nobody can store the same one again.

**Codes.** Coded like an invite, with the same checksum, behind `#` in `https://<address>/i#<code>`:

| Kind | First byte | Then |
|---|---|---|
| invite | `03` | as below |
| pass | `23` | key of the front desk (32), private key of the pass (32), length of the name (1), name of the front desk, its address |
| setup | `33` | key of the front desk (32), private key of the setup (32), its address |
| backup of a room | `43` | as below |
| backup of an owner | `53` | key of the front desk (32), private owner key (32), its address |

The name is what the owner typed, 1 to 32 characters like a display name. Nothing proves it, so the window always shows it with the address and the three words. A name with
hidden or reversing characters is refused.

**A file** has the ending `.alan`, holds exactly one such link and at most one line end, in UTF-8, and at most 4 KB. Any of the codes may be in it. Nothing else is read from
it. A QR code holds the link.

**Three words** stand for a key where people compare or tell things apart, such as `amber-tiger-moon`: SHA-256 over `"alan/v3/words\0"` and the key, its first 33 bits, 11 for each
word, in a list of 2048 that never changes. They are for the eye only: no program decides or looks up anything by them.

**Paths and requests of the front desk**

- `GET /v1/live` from an unknown device takes `Alan-Pass: <pass>.<proof>` instead of `Alan-Invite`. `proof` is the pass key's signature over
  `"alan/v3/pass\0"`, the key of the front desk and the device id, 32 bytes each. For a setup or an owner's backup the header is `Alan-Owner: setup.<proof>`
  or `Alan-Owner: owner.<proof>`, with the domains `"alan/v3/setup\0"` and `"alan/v3/owner\0"`.
  A connection opened with `setup` can ask for nothing but `setup`.
- A pass that is wrong, unknown, used up, expired or withdrawn always gets the same answer, status 403 with `not_allowed`, and takes the same way through the program. A valid
  invite gets `pass_needed` if invites do not let in. Unknown devices have at most 20 attempts an hour for each internet address, /64 for IPv6.

| `do` | Fields | Does |
|---|---|---|
| `setup` | `owner` (public key), `proof`, `registry` | Once, for a device that came with the setup key: stores the owner key and the first registry. `proof` is the setup key's signature over `"alan/v3/new-owner\0"`, the key of the front desk and `owner`; a domain of its own, so that no proof of a device passes for an owner. Answer: `create`, `owner`, `invites_let_in`. Of two devices at once, the first counts and the other is cut off |
| `use_pass` | `pass`, `proof` | For a known device that gains the right to create rooms |
| `set_pass` | `doc` | Owner only. At most 100 open passes, and 200 new ones a day |
| `close_pass` | `pass` | Owner only. Who came with it stays |
| `passes` | | Owner only: `passes: [{pass, uses, used, expires, create}]` |

**Setting up.** `SETUP` is a setting of the deployment: public setup key, a dot, and the Unix time when it ends, at most one hour after it was made. The script that deploys the
front desk makes the pair on the hoster's PC, gives the front desk only the public half, waits until `GET /v1/desk` names that key, and prints the setup link. So nobody else can become the
owner by being first at the address. A front desk that has an owner ignores `SETUP` for good; one without an owner answers `not_allowed` to everybody
else. Who has the owner's backup code can add a device to `owners`. The script is `npm run setup` in `front-desk/`, which also updates a front desk.

If the answer to `setup` gets lost, the same link works again on that PC and finds out whether it was done. The backup code is kept in memory until it is shown; if Alan ends before
that, `add_desk` answers without `backup`.

**Requests of the pipe**

| `do` | Fields | Meaning |
|---|---|---|
| `read_code` | `text`: a code, a link, or the content of a file | Says what it is without connecting anywhere: `kind` (`invite`, `pass`, `setup`, `room_backup`, `owner_backup`), `address`, `words`, `name?`, `known: bool` (this front desk is here already). Else the error `bad_code`, or `newer_format`, `older_format` or `bad_desk` |
| `add_desk` | `code`: pass, setup or owner's backup | Answer: `desk`, and for a setup `backup`, the owner's backup code. Until `backup_kept`, and for a day at most, the same setup link brings it again. Errors: `not_let_in` for a pass, `setup_over`, `not_allowed` for an owner's backup, `bad_request` for codes of rooms |
| `restore_room` | `code` | Answer: `room`. Writes this device into the list, also if it was removed, and makes it the room's creator if it may create rooms there |
| `forget_desk` | `desk` | Only without rooms there, else `has_rooms`; and not where this device is the only owner, else `only_owner`. Deletes the owner key and the notes here. For an owner, the front desk has to answer, unless another key answers at its address or it has blocked this device |
| `backup_kept` | `desk` | The user has kept the owner's backup code: from now on nothing shows it again |
| `make_pass` | `desk`, `name`, `uses`, `days`, `create`, `note` | Owner. Answer: `pass`, `link`, shown once. `note` stays on this PC |
| `close_pass` | `desk`, `pass` | Owner |
| `passes` | `desk` | Owner. Answer: `passes: [{pass, note, uses, used, expires, create}]` |
| `desk_rules` | `desk`, `invites_let_in` | Owner, with elevated admin rights like the other changes of the registry |

`join` stays for invites, and adds their front desk. `admin_overview`, `admin_creators` and `admin_ban` get a field `desk`. `create_room` without `desk` works while exactly one front
desk allows it, else `which_desk`. An owner cannot ban the own device (`protected`). Making a pass needs no elevation: it lets somebody into the front desk, not into a room. The guard still signs
a pass only in the shape above, and at most 20 an hour, counted since the service started.

A code with the key of a front desk that is known here, but with another address, is refused everywhere (`other_address`): whoever sits at that address could stand between
the two, and the three words would be the right ones.

The guard keeps the highest version of each registry that it has signed, and signs no change that changes nothing, so that an old registry cannot be brought back.

A front desk that came with an invite goes when this device has left its last room there. One that came with a pass, or that this device owns, stays until `forget_desk`.

`on` works without any front desk. `name` is what the last pass called it. While `up` is false, `create` and `owner` are false and `invites_let_in` is true, as they are not known.
In `state`, a desk is `{"id","address","words","name":text|null,"up","create","owner","invites_let_in"}`. New error codes: `bad_code`, `pass_needed`, `not_let_in` (any refused pass), `has_rooms`, `only_owner`, `which_desk`,
`setup_over`, `other_address`.

## Service pipe

Windows: `\\.\pipe\alan`, access for the user who sits at the PC now, SYSTEM and Administrators, never over the network. The
user may read and write but not add an end to the pipe; the client checks that its owner is SYSTEM or the administrators. Linux: `/run/alan.sock`. One JSON object per line; requests at most 64 KiB, answers and events at most 1 MiB.
Requests `{"id": n, "do": NAME, ...}`, answers `{"id": n, "ok": true, ...}` or `{"id": n, "ok": false, "error": code, "message"}`.
Events `{"event": NAME, ...}`. The connection that sent `on` owns the network: when it closes, the service switches off.

| `do` | Fields | Meaning |
|---|---|---|
| `hello` | `protocol: 2` | answer: `version`, `admin: bool`, `state`; the device's id is `state.me.id` |
| `on`, `off` | | power |
| `set_name` | `name` | own display name |
| `join` | `code` | invite link or code |
| `leave` | `room` | |
| `switch_room` | `room`, `on` | |
| `lan_room` | `room` or null | |
| `host` | `room`, `ports: [{proto, port}]`, `label`, `game?` | `game` is the UUID of something hosted already, to change it; answer: `game` |
| `unhost` | `game` | |
| `create_room` | `name`, `desk?` (its key; needed if several allow it) | answer: `room`, `backup` (the room key's backup code, shown once) |
| `rules` | `room`, changed fields | |
| `invite` | `room`, `label`, `hours` | answer: `link` |
| `remove_member` | `room`, `device` | `id` is always the request number, `device` a device id |
| `set_only` | `room`, `device`, `only` or null | |
| `set_machine` | `room`, `device`, `machine: bool` | |
| `set_site` | `room`, `site?`, `name`, `device` | a new site, or with its UUID a changed one; answer: `site` |
| `remove_site` | `room`, `site` | |
| `find_lan_games` | `on` | |
| `cancel_invite` | `room`, `invite` | deletes it at the front desk and, as admin, puts it into `closed_invites` |
| `delete_room` | `room` | |
| `relay_host` | `on`, `url` | runs a relay here, offered in the rules of own rooms |
| `admin_overview` | `desk` | answer: `rooms`, `devices`, `passes`; shapes in `app/src/model.ts`, with names only from this device's own rooms. All `admin_...` only with the owner key of that front desk here; the two that change something, and `desk_rules`, only from a client with elevated admin rights, else `needs_admin` |
| `admin_creators` | `desk`, `device`, `allowed` | |
| `admin_ban` | `desk`, `device`, `banned` | |

The `state` event carries everything the window shows, whenever something changes and at most twice a second:

    {"event":"state","power":"off|starting|on|stopping","problem":null|{"code","message"},
     "me":{"id","name","ip"},"relay":{"host","own":bool}|null,"lan_room":id|null,"find_lan_games":bool,
     "rooms":[{"id","name","on":bool,"dead":bool,"expires","role":"owner|admin|member",
       "may":{"invite":bool,"remove":bool,"names":bool,"rules":bool},
       "members":[{"id","name","full":text|null,"ip","online":bool,"path":"direct|relayed|none","rtt_ms":null|n,"admin":bool}],
       "sites":[{"id","name","full","device","https":bool}],
       "desk":key,"hosted":[{"id","label","by","ports"}]}],
     "hosting":[{"id","label","room","ports"}],
     "desks":[{"id","address","words","name":text|null,"up":bool,"create":bool,"owner":bool,"invites_let_in":bool}]}

`hello.admin` says whether this device owns any front desk. `state` also has `relay_host: {on, url}`; a room has `rules` (its current
rules) and, where `may.invite`, `invites: [{invite, label, expires, mine}]`; a member has `only`,
`owner` (true for the device in `created_by`) and `machine` (a server or the like instead of somebody's PC). App and service must have
the same version, else the window does not connect. The pipe's owner may be SYSTEM or the Administrators group.

Problem codes: `no_internet`, `desk_down` (none of the front desks answers), `desk_changed` (one has another key than its invite said), `older_desk` (one does not understand this Alan yet), `range_in_use`, `adapter_failed`, `clock_wrong`, `update_needed`,
`identity_damaged`, `name_lookup_bypassed`, `port_in_use` (a fixed UDP port is still taken after 10 s; Alan is off then).

## Windows service

`alan-service.exe`, started on demand by the app, ends 10 s after its last client and when another user becomes active. State in
`ProgramData\Alan\<SID>`, for SYSTEM and administrators only: each Windows account has its own identity. A folder that somebody
else made is moved aside unread; one of ours that was opened to others is refused. Keys are encrypted with DPAPI for SYSTEM. A plain key that
an administrator puts into that folder is encrypted when it is first read.

It is two processes of the same program:

| | Part with rights | Internet part |
|---|---|---|
| Runs as | SYSTEM | LocalService without privileges, low integrity, only the groups Everyone, Users and Restricted; in a job that ends with the first part and allows no other program, on an empty desktop of its own (`sandbox.rs`) |
| Does | the adapter, the name rule, the firewall, files and keys, the pipe `alan` and who there is an administrator | rooms, friends, relays, the front desks, the name server's answers |
| Has | owner keys, the keys of rooms, and the key of this PC's certificate authority | the device key, in memory only: iroh needs it to connect |

They talk over pipes that the internet part inherits; it has no name to open. It can ask for what the enum `Ask` in `guard.rs` lists.
The part with rights checks each request again, because the other part may have been taken over:
- A room's key signs only correct documents of that room. While the internet part runs, it can ask for those at any time.
- An owner key signs a change of the registry only within 60 seconds after an administrator asked at the pipe for exactly that one, at exactly that front desk. One change needs nobody: adding this device to
  `owners`, which the key is here for.
- It signs passes only in their right shape, at most 20 an hour, and a proof that this device acts for the owner. No other key replaces it.
- The adapter gets only the home address of the device key.
- Packets enter Windows only from 10.213.0.0/16 and only to this device's address, multicast or broadcast.
- Never-open ports stay closed, for hosted games and for a relay.
- It certifies websites, but only names of two parts below `.alan`, and only for this PC. See "Certificates".
- What it logs is marked `[internet]`, and limited to 1 MiB for each run.

The backup codes of new rooms and owner keys pass through the internet part once, when they are made, and again when somebody enters one. If either part ends, the other does too.

While on, and never otherwise: one name rule (NRPT, own id, gone after a restart of Windows) and firewall rules in the group
`Alan` on our adapter only: a block for the never-open ports, and one permission per hosted port from `10.213.0.0/16`. A crash
makes Windows start the service once more, which cleans up. One more rule of the group is not tied to the adapter, and exists
only while a relay listens here: `Alan: relay TCP <port>`, incoming, from anywhere, for `alan-service.exe` and this port only.

The adapter belongs to the whole PC: while Alan is on, programs of every Windows user on it can use the network. An elevated
client counts as one only if it opened the pipe with SECURITY_IDENTIFICATION and static tracking.

## Names

A name server answers inside the adapter at `10.213.0.53`, UDP and TCP port 53, for `.alan` only:
- `<member>.<room>.alan` for each member, made from the display name: without accents, in lower case, everything else than `a-z 0-9` as
  `-`, at most 32 characters. A name with nothing left has none. If it is taken, the member is `<member>-2`: sites come first, then members in
  the order of the list, so that nobody who joins can take an address from somebody who is there.
- `<site>.<room>.alan` from the `sites` of a room that is on. Of rooms with the same name, the second that this device got is `<room>-2`.
  A room that is off still counts, so that a name never changes its meaning by a switch. There are no names without a room.
- `A` records only, TTL 30. Everything else under `.alan`: NXDOMAIN, or no data for other types. Other domains: REFUSED.

## Certificates

Every Alan has an authority of his own (`crates/pki`), and only his PC trusts it. On Windows it belongs to the PC, for all accounts:

- The installer makes it and adds the root to Windows' trusted roots. Each start of the service repairs that. Uninstalling removes both.
- Root and issuing certificate: ECDSA P-256, 10 years; the second cannot make further authorities. Both carry critical name constraints:
  DNS `alan` only, no IP addresses, email and URI names only at the reserved domain `invalid` (a name type that is not mentioned would be
  unrestricted). Both are for servers only.
- The root's key is thrown away after its one signature. The issuing key is encrypted, and only the part with rights has it.
- In the last year of the root, the next start makes a new one.
- Other roots that an Alan made, or that an older installer brought, are removed. Such a root has the organization `Alan` and is limited
  to `.alan`; no other is touched.

**Where https ends.** A gateway with a website (`--forward https:<port>=<host>:<port>`) makes a key at its start and keeps it in memory. It
shows the public half to each player, whose Alan certifies it for the names that lead to this gateway in the player's own
book, up to 100, for 14 days, and again every day or when the names change. The gateway keeps one certificate for each player and answers a browser with that player's own.
So the browser's encryption ends at the gateway, and the player's Alan reads nothing.

A member who shows a key gets certificates for its own names only, and only from those who share a room with it. The key cannot change
within a connection. The part with rights checks again that the names are two parts below `.alan`.

A gateway speaks HTTP/1.1 with the browser, and plain HTTP with the web server behind it.
