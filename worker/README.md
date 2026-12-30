# Alan: control service

A Cloudflare Worker that stores the signed documents of all rooms, gives each device its address, accepts each invite
once, and passes changes on to everybody online. `../DESIGN.md` is the contract. Nobody has to trust it: every client
checks every document again.

## Run and test

Needs Node 22.19 or newer. Nothing here signs in anywhere; everything runs on this PC.

```powershell
Set-Location C:\src\alan\worker
npm install
npm run typecheck
npm test          # all tests, in Cloudflare's own runtime; vectors.json comes from alan-core, see scripts/vectors.mjs
npm run try       # starts a local instance and goes through the whole life of a room
npm run dev       # a local instance to work with; settings and a test ADDRESS_KEY go into .dev.vars
```

## Settings

In `wrangler.jsonc`, under `vars`. None of these is secret.

| Name | Meaning |
|---|---|
| `ALAN_KEY` | Public half of the Alan key. While empty, nobody can create a room |
| `ADMIN_IDS` | Ids of the devices that may see the admin overview and close any room, separated by commas |
| `DOWNLOAD_URL` | https address of the installer, for the invite page |

One is secret and never stands in a file of this repository: `ADDRESS_KEY`, 64 hex digits, the seed of the key that signs
addresses. Its public half is built into the app. Without it the Worker answers 503 to everybody who wants to register or
join. If it is lost or changed, all addresses have to be signed again and the app needs a new version, so keep a copy in
a password manager.

## Deploy

Live since 2026-12-29 at `https://desk.example.com`. What follows is how that was done; later changes are step 1 and
`npx wrangler deploy`.

By the owner. The id of the owner's device must be in `ADMIN_IDS`: every other new device needs an invite, and without a
first room there are none.

1. Fill in the settings in `wrangler.jsonc`.
2. If there is a domain at Cloudflare, add this to `wrangler.jsonc` and set `workers_dev` to `false`. Otherwise the
   Worker can also be reached at its `workers.dev` address, where the rule of step 4 does not apply.

   ```jsonc
   "routes": [{ "pattern": "alan.example.com", "custom_domain": true }]
   ```
3. Sign in, make the address key, and deploy. The second command shows the public half, for the app.

   ```powershell
   Set-Location C:\src\alan\worker
   npx wrangler login
   node scripts/address-key.mjs address-key.json
   npx wrangler deploy --secrets-file address-key.json
   ```

   Move `address-key.json` to a password manager and delete it here. Later deploys are `npx wrangler deploy`; the secret stays.
   `npx wrangler secret put ADDRESS_KEY` asks for a new value.
4. In the Cloudflare dashboard, open the domain and create a rate limiting rule:
   - expression `(starts_with(http.request.uri.path, "/v1/")) or (http.request.uri.path eq "/i")`: all of Alan's own paths,
     and none of the other sites on the domain. On example.com the MyGame launcher downloads its files, far more than
     40 in 10 seconds.
   - more than 40 requests in 10 seconds from one address
   - block, for 10 seconds

### What the rule can do

The free plan has [one rule](https://developers.cloudflare.com/waf/rate-limiting-rules/). It can look at the path only, not
at the host, so it also applies to other sites on the same domain. Other paths of ours only answer 404, but
they count towards the daily quota and are not limited. It counts per address over 10 seconds and blocks for 10
seconds; no other periods are offered. Each data center
[counts for itself](https://developers.cloudflare.com/waf/rate-limiting-rules/request-rate/).

An app in three rooms sends 6 requests when it starts, a gateway about 4. Even five of them starting at once behind one
router stay below 40.

The rule stops accidents and simple floods. **It does not protect the
[100,000 requests a day](https://developers.cloudflare.com/workers/platform/limits/).** One address that stays just below
40 in 10 seconds sends 345,600 a day, and empties the quota in about 7 hours; several addresses are faster. To make that
impossible for one address the limit would have to be 11, which a family that starts its PCs together would reach.
The Worker's own limits protect storage and the other quotas, but every request that reaches it counts, refused or not.

When the quota is gone, members with a valid list still connect; invites, joins and changes wait until midnight UTC. If
somebody does this on purpose, the ways out are blocking the address by hand in the dashboard, or the paid plan.

## What is stored

In one SQLite-backed Durable Object:

- the registry, and of each room its documents, its open invites, the joins made with them, and how many devices each registered
- of each device: key, address inside Alan, when it was first and last seen, version of the app, and the nonces of the
  last minutes
- how many devices came in today by whose invites, until the next day
- ids of deleted rooms, so that old documents cannot bring one back

Not stored and not logged: internet addresses (counted in memory for the rate limits), traffic, what somebody plays. The
Worker's logs are switched off. A device is never forgotten: it keeps the signature for its address, so nobody else may get
the same one. There are 64,516 addresses; the Worker stops at 20,000 devices, so that a free one is always found quickly.

## How it is built

| File | Does |
|---|---|
| `src/index.ts` | Routes, size and rate limits, signature of the request |
| `src/control.ts` | The Durable Object: storage, rooms, live connections |
| `src/docs.ts`, `src/rooms.ts` | The rules of `crates/core`: one document, and who may change what |
| `src/crypto.ts` | Strict Ed25519 on top of WebCrypto |
| `src/limits.ts` | All limits in one place |
| `src/page.ts` | The invite page |

There is one object for everything, not one per room. `/v1/live` is one connection for several rooms, and a connection
can live in one object only; bans and addresses also concern all rooms. All waiting (reading, checking signatures) comes
before a change, and the change itself never waits, so two requests cannot act on the same old state.

## Details beyond the contract

- In `POST /v1/device`, `version` may be left out. The admin overview shows it.
- A new device that is refused hears `not_allowed` whatever the reason, and nothing is written. Only an `invite` of the
  wrong form is a `bad_request`. After 15 refusals an hour, an internet address gets `limit` for new devices.
- `PUT` takes any higher version signed by the room key, and from an admin exactly the next. A list made under rules that
  are not here yet gets a 409 with the stored rules as `current`: send the rules first, then the list.
- A list that is refused because of its entries gets a `bad_request` with `ids`: the devices that are unknown here, or
  whose address or `ip_sig` is wrong. Without them, the same list is accepted.
- New devices a day: 20 by the invites of one device or key, 40 into one room, 60 into all rooms that one device has made,
  200 together. Whoever comes too late gets `limit`. Deleting an invite or a room gives nothing back.
- A room counts for the device that made it, 20 at most. Its place as creator goes only to a member whom the registry
  allows to create rooms and who has fewer than 20.
- Subscribe first (`{"rooms": [...]}`), then `GET` the rooms: then no change can fall in between. A new `{"rooms"}`
  replaces the last one. Send it again after joining a room.
- `closed` means deleted, removed or never a member. A removed device does not get the list that removes it.
- Send the text `ping` about once a minute; `pong` comes back and costs nothing. A client that pinged once and then falls
  silent for three minutes is taken for offline. One that never pings stays online until its connection breaks.
- Close codes: 4400 bad message or too many, 4403 banned, 4408 silent, 4409 replaced by a newer connection.
