# Alan: front desk

Part of [Alan](../README.md). [Host a front desk](../docs/hosting.md) is the guide without a terminal.

A Cloudflare Worker that stores the signed documents of rooms, registers devices, accepts each invite
once, and passes changes on to everybody online. It sees ids and no names. [The design](../docs/design.md) is the contract. Nobody has to trust it: every Alan
checks every document again. In Cloudflare and in some file names it is still called "control".

## Run and test

Needs Node 22.19 or newer. Nothing here signs in anywhere; everything runs on this PC. All commands on this page run in the folder `front-desk`.

```powershell
npm install
npm run typecheck
npm test          # all tests, in Cloudflare's own runtime; vectors.json comes from alan-core, see scripts/vectors.mjs
npm run try       # starts a local instance and goes through the whole life of a room
npm run setup -- --local 8791   # a local instance to work with, and the link that makes you its owner
```

## Settings

In `wrangler.jsonc`, under `vars`. None of these is secret.

| Name | Meaning |
|---|---|
| `DOWNLOAD_URL` | https address of the installer, for the page behind links |
| `RELAY_URL` | https address of a relay that all rooms here may use. Empty: iroh's free ones |

`SETUP` comes from the script below: the public half of the key in the setup link, a dot, and the Unix time when the link ends. A front desk
that has an owner ignores it.

There are no secrets to set. The front desk makes its own key at the first request and keeps it in its storage; its public half is in every invite. **If the
storage is lost, that key is too, and every room has to be made anew.**

## Set up, and update

Needs an account at Cloudflare; the free plan is enough. A domain there is optional.

1. Fill in the settings in `wrangler.jsonc`, if you want any.
2. Sign in and set up, with your own domain or without one:

   ```powershell
   npx wrangler login
   npm run setup -- desk.example.com
   ```

   Without a domain it is `npm run setup`, and the address ends in `workers.dev`.
3. The script makes a pair of keys, deploys with the public half, waits until the front desk answers, and prints the setup link. Open it on your own
   PC: Alan makes the owner key there and shows its backup code, once. The link works once and for an hour. After that hour, run the script again.
4. With a domain, open it in the Cloudflare dashboard and create a rate limiting rule. At a `workers.dev` address there is none.
   - expression `(starts_with(http.request.uri.path, "/v1/")) or (http.request.uri.path eq "/i")`: all of Alan's own paths,
     and none of the other sites on the domain
   - more than 40 requests in 10 seconds from one address
   - block, for 10 seconds

A second front desk beside the first, such as one to try things with, needs a name of its own. Everything in it is separate, but both share the daily
quota of the account. An update of it needs the same name again. Without the name, the first one is changed.

```powershell
node scripts\setup.mjs --name alan-trial
```

An update is step 2 again, with the same domain. The owner, the rooms and the devices stay. **An Alan and a front desk with
different formats do not talk to each other**, so both change on the same day.

A front desk from before there were owners lets nobody in until somebody has opened its setup link. The rooms and devices stay; who may create
rooms and who is banned has to be set again.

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
- the public half of the owner key, the registry (who owns the front desk, who may create rooms, who is banned), and of each room its documents, open invites, the joins made with them, and how many devices each registered
- of each pass: its public key, how many devices it lets in, until when, which devices came with it, and whether it was withdrawn. 30 days after its end it is forgotten
- which devices got the right to create rooms from a pass
- of each device: key, when it was first and last seen, version of the app, and the nonces of the last minutes
- how many devices came in today by whose invites, until the next day
- ids of deleted rooms, so that old documents cannot bring one back

What a pass is for stays on the PC of its owner. Names of rooms, people, games and sites, labels and relays are in there only as sealed texts that it cannot open; a test
searches the whole storage and all messages for them. Where somebody can be reached stays with the connection.

Errors that should not happen are written nowhere, but shown while somebody signed in to the account watches:
`npx wrangler tail alan`. An Alan then only says "That was a lot in a short time".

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
| `src/page.ts` | The page behind links |
| `scripts/setup.mjs`, `scripts/options.mjs`, `scripts/link.mjs` | Setting up and updating, what it was asked to do, and the setup link |

There is one object for everything, not one per room: one connection serves several rooms and can live in one object only, and blocks concern
all rooms. All waiting (reading, checking signatures) comes before a change, and the change itself never waits, so two requests
cannot act on the same old state.

## What it costs

The free plan is enough. Answers and news cost nothing, 20 messages from a client count as one request, and pings neither wake the object nor count
as time. A PC that is always on makes about 15 requests a day. At a limit, Alan waits and goes on with what it has.

## Details beyond the contract

- A new device that is refused hears `not_allowed` whatever the reason, and nothing is written. After 20 refusals an hour, an
  internet address gets `limit` for new devices.
- Who shows a good invite where invites do not let in hears `pass_needed`. Whoever has the key of a room gets in with it all the same: that device
  was let in once, and has only been lost.
- At most 100 passes are open, and 200 are made a day.
- `GET /v1/desk` also says whether there is an owner.
- Any device that is known and not blocked may connect, also without a room.
- New devices a day: 20 by the invites of one device or key, 40 into one room, 60 into all rooms that one device has made,
  200 together. Whoever comes too late gets `limit`. Deleting an invite or a room gives nothing back.
- A room counts for the device that made it, 20 at most. Its place as creator goes only to a member who may create rooms and has fewer than 20.
- A removed device does not get the list that removes it, only `closed`.
- The sealed relays of one connection may have 12 KiB together, because they are kept with it.
