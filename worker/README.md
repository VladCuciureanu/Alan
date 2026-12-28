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
npm run dev       # a local instance to work with; settings can go into .dev.vars
```

## Settings

In `wrangler.jsonc`, under `vars`. None of them is secret.

| Name | Meaning |
|---|---|
| `ALAN_KEY` | Public half of the Alan key. While empty, nobody can create a room |
| `ADMIN_IDS` | Ids of the devices that may see the admin overview and close any room, separated by commas |
| `DOWNLOAD_URL` | https address of the installer, for the invite page |

## Deploy

By the owner. The id of the owner's device must be in `ADMIN_IDS`: every other new device needs an invite, and without a
first room there are none.

1. Fill in the settings in `wrangler.jsonc`.
2. If there is a domain at Cloudflare, add this to `wrangler.jsonc` and set `workers_dev` to `false`. Otherwise the
   Worker can also be reached at its `workers.dev` address, where the rule of step 4 does not apply.

   ```jsonc
   "routes": [{ "pattern": "alan.example.com", "custom_domain": true }]
   ```
3. Sign in and deploy:

   ```powershell
   Set-Location C:\src\alan\worker
   npx wrangler login
   npx wrangler deploy
   ```
4. In the Cloudflare dashboard, open the domain and create a rate limiting rule. The free plan has one, counted per
   internet address over 10 seconds:
   - when the path starts with `/v1/`
   - more than 50 requests in 10 seconds
   - action: block, for 10 seconds

Step 4 matters because a flood uses up the free 100,000 requests a day even when each one is refused: the Worker has to
run to refuse it. The rule stops a flood from a few addresses, not one from very many. When the quota is gone, members
with a valid list still connect; only invites and changes wait until midnight UTC.

## What is stored

In one SQLite-backed Durable Object:

- the registry, and of each room its documents, its open invites, the joins made with them, and how many devices each registered
- of each device: key, address inside Alan, when it was first and last seen, version of the app, and the nonces of the
  last minutes
- ids of deleted rooms, so that old documents cannot bring one back

Not stored and not logged: internet addresses (counted in memory for the rate limits), traffic, what somebody plays. The
Worker's logs are switched off. A device that was in no room for 30 days without a sign of life is forgotten.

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
- Subscribe first (`{"rooms": [...]}`), then `GET` the rooms: then no change can fall in between. A new `{"rooms"}`
  replaces the last one. Send it again after joining a room.
- `closed` means deleted, removed or never a member. A removed device does not get the list that removes it.
- Send the text `ping` about once a minute; `pong` comes back and costs nothing. A client that pinged once and then falls
  silent for three minutes is taken for offline. One that never pings stays online until its connection breaks.
- Close codes: 4400 bad message or too many, 4403 banned, 4408 silent, 4409 replaced by a newer connection.
