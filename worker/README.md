# Alan: front desk

A Cloudflare Worker that stores the signed documents of rooms, registers devices, accepts each invite
once, and passes changes on to everybody online. It sees ids and no names. `../DESIGN.md` is the contract. Nobody has to trust it: every Alan
checks every document again. In Cloudflare and in some file names it is still called "control".

## Run and test

Needs Node 22.19 or newer. Nothing here signs in anywhere; everything runs on this PC.

```powershell
Set-Location C:\src\alan\worker
npm install
npm run typecheck
npm test          # all tests, in Cloudflare's own runtime; vectors.json comes from alan-core, see scripts/vectors.mjs
npm run try       # starts a local instance and goes through the whole life of a room
npm run dev       # a local instance to work with; settings go into .dev.vars
```

## Settings

In `wrangler.jsonc`, under `vars`. None of these is secret.

| Name | Meaning |
|---|---|
| `ALAN_KEY` | Public half of the Alan key. While empty, nobody can create a room |
| `ADMIN_IDS` | Ids of the owner's devices, separated by commas: they need no invite, may see the overview and may delete any room |
| `DOWNLOAD_URL` | https address of the installer, for the invite page |
| `RELAY_URL` | https address of a relay that all rooms here may use. Empty: iroh's free ones |

There are no secrets to set. The front desk makes its own key at the first request and keeps it in its storage; its public half is in every invite. **If the
storage is lost, that key is too, and every room has to be made anew.**

## Deploy

Live since 2026-12-29 at `https://desk.example.com`, in the version before format 3. What follows is how that was done; later changes are step 1 and
`npx wrangler deploy`. **An Alan and a front desk with different formats do not talk to each other**, so both change on the same day.

The version with format 3 uses a new object (`desk`), which starts empty. The old one (`control`), with names that can be read, stays in Cloudflare untouched
until somebody removes it.

By the owner. The id of the owner's device must be in `ADMIN_IDS`: every other new device needs an invite, and without a
first room there are none.

1. Fill in the settings in `wrangler.jsonc`.
2. If there is a domain at Cloudflare, add this to `wrangler.jsonc` and set `workers_dev` to `false`. Otherwise the
   Worker can also be reached at its `workers.dev` address, where the rule of step 4 does not apply.

   ```jsonc
   "routes": [{ "pattern": "alan.example.com", "custom_domain": true }]
   ```
3. Sign in and deploy.

   ```powershell
   Set-Location C:\src\alan\worker
   npx wrangler login
   npx wrangler deploy
   ```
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

An app sends one request when it starts, however many rooms it has. Even many PCs starting at once behind one router stay below 40.

The rule stops accidents and simple floods. **It does not protect the
[100,000 requests a day](https://developers.cloudflare.com/workers/platform/limits/).** One address that stays just below
40 in 10 seconds sends 345,600 a day, and empties the quota in about 7 hours; several addresses are faster. To make that
impossible for one address the limit would have to be 11, which a family that starts its PCs together would reach.
The Worker's own limits protect storage and the other quotas, but every request that reaches it counts, refused or not.

When the quota is gone, members with a valid list still connect; invites, joins and changes wait until midnight UTC. If
somebody does this on purpose, the ways out are blocking the address by hand in the dashboard, or the paid plan.

## What is stored

In one SQLite-backed Durable Object:

- its own key
- who may create rooms and who is blocked, and of each room its documents, open invites, the joins made with them, and how many devices each registered
- of each device: key, when it was first and last seen, version of the app, and the nonces of the last minutes
- how many devices came in today by whose invites, until the next day
- ids of deleted rooms, so that old documents cannot bring one back

Names of rooms, people, games and sites, labels and relays are in there only as sealed texts that it cannot open; a test
searches the whole storage and all messages for them. Where somebody can be reached stays with the connection.

Not stored and not logged: internet addresses (counted in memory for the rate limits), traffic, what somebody plays. The
Worker's logs are switched off. A device is never forgotten; the Worker stops at 20,000.

## How it is built

| File | Does |
|---|---|
| `src/index.ts` | Routes, size and rate limits, signature of the request |
| `src/control.ts` | The Durable Object: storage, rooms, live connections |
| `src/docs.ts`, `src/rooms.ts` | The rules of `crates/core`: one document, and who may change what |
| `src/crypto.ts` | Strict Ed25519 on top of WebCrypto |
| `src/limits.ts` | All limits in one place |
| `src/page.ts` | The invite page |

There is one object for everything, not one per room: one connection serves several rooms and can live in one object only, and blocks concern
all rooms. All waiting (reading, checking signatures) comes before a change, and the change itself never waits, so two requests
cannot act on the same old state.

## What it costs

The free plan is enough. Answers and news cost nothing, 20 messages from a client count as one request, and pings neither wake the object nor count
as time. A PC that is always on makes about 15 requests a day. At a limit, Alan waits and goes on with what it has.

## Details beyond the contract

- A new device that is refused hears `not_allowed` whatever the reason, and nothing is written. After 15 refusals an hour, an
  internet address gets `limit` for new devices.
- Any device that is known and not blocked may connect, also without a room.
- New devices a day: 20 by the invites of one device or key, 40 into one room, 60 into all rooms that one device has made,
  200 together. Whoever comes too late gets `limit`. Deleting an invite or a room gives nothing back.
- A room counts for the device that made it, 20 at most. Its place as creator goes only to a member who may create rooms and has fewer than 20.
- A removed device does not get the list that removes it, only `closed`.
- The sealed relays of one connection may have 12 KiB together, because they are kept with it.
