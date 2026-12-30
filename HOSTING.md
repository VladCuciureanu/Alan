# Host a front desk

A front desk lets your friends' Alans find out who belongs to which room. This page takes you from nothing to your own, without knowing
Cloudflare or a terminal.

**You need this only once for a whole group.** If a friend has one already, ask for a pass instead.

## What it is

The front desk is a small program on the computers of Cloudflare, a company that runs a large part of the internet's websites. It keeps the newest list
of each room, passes changes on, and tells friends where to find each other. Your PC does not have to be on for it.

**Games do not go through it.** Friends play directly with each other, or through a relay. Do not try to turn it into a relay, a VPN or a proxy:
[Cloudflare's terms](https://www.cloudflare.com/terms/) forbid that (section 2.2.1), and they could close your account.

**What you see as its host:** ids, which are long numbers, and which of them share a room, who may change it, and who is connected. You do not see the
names of people, rooms or games, because they are locked before they leave your friends' PCs. The front desk does not store internet addresses, but Cloudflare
sees them, as every website's host does.

**What you can do:** decide who gets in, who may create rooms, block a device and delete a room. You cannot add yourself to somebody's room.

## What it costs

Nothing. Cloudflare's free plan is enough. If one of its limits is reached, the front desk pauses until midnight UTC, and nothing is billed. Only
if you choose a paid plan yourself can there be costs.

| Free each day | Allowed | What that means |
|---|---|---|
| [Requests](https://developers.cloudflare.com/workers/platform/limits/) | 100,000 | A PC that is always on needs about 15, so a hundred friends use 1 or 2 % |
| [Entries written](https://developers.cloudflare.com/durable-objects/platform/pricing/) | 100,000 | A few for each start of Alan and each change of a room |
| Entries read | 5,000,000 | Far more than friends need |
| Computing time | 13,000 GB-seconds | Waiting costs none |
| Storage, in all and not each day | 5 GB | A room's list has at most 256 KB |

Before Cloudflare's limits, you would meet Alan's own: 1,000 PCs connected at once, 500 rooms, 250 members in a room, and 200 new devices a day.

While it pauses, friends who know each other go on playing. Joining and changes wait. Somebody who wants to annoy you can use up the free requests on
purpose; then the same happens, until the next day.

*Cloudflare's numbers were checked on 2026-12-30.*

## Set it up

### 1. Prepare

1. Make a [Cloudflare account](https://dash.cloudflare.com/sign-up) and confirm your e-mail address. Use a long password and switch on two-factor
   authentication: whoever gets into the account can delete the front desk.
2. In Cloudflare's dashboard, open **Workers & Pages** and find **Your subdomain**. Choose a name there. It becomes part of the front desk's address,
   which everybody with an invite sees, and it **cannot change later** without starting again. So no real name, if you do not want that.
3. Install [Node.js](https://nodejs.org), the version marked LTS.
4. Install Alan on your PC and start him once.
5. Download the source of the same version as your Alan: on this project's page on GitHub, open Releases and choose "Source code (zip)". Unpack
   it into a folder that you keep, because updates need it.

### 2. Deploy

"Deploy" means: copy the program to Cloudflare and start it there. In the unpacked folder, open the folder `worker`, click with the right mouse button on
an empty place, and choose **Open in Terminal**. Type these lines, each followed by Enter:

```powershell
npm ci
npx wrangler login
```

The first one fetches the tools and takes a minute. If Windows says that running scripts is disabled, write `npm.cmd` and `npx.cmd` instead of `npm` and
`npx`. The second one opens your browser, where you allow Wrangler, Cloudflare's own tool, to use your account. Then:

<!-- TO CHECK when the deploy script is there (DESIGN.md, "Setting up"): the name of this command, what it asks, and what it prints. -->
```powershell
npm run deploy
```

It copies the front desk to your account, waits until it answers, and prints a **setup link**.

### 3. Become the owner

**The setup link works once and for one hour.** Whoever uses it first owns the front desk, so do not send it to anybody.

1. In Alan, choose "Add a front desk" and paste the link. At the first start, the same field is called "Drop your invitation here".
2. Alan asks: "Set up this front desk? You will be its owner." Say yes.
3. He shows the **owner's backup code**, only this once. Put it into your password manager or on paper, before anything else.

If the hour is over, run the command from step 2 again. It makes a new link as long as there is no owner.

### The owner's backup code

Your PC now has the key of the front desk. The code is a copy of it. **If you lose both,** the rooms go on, but nobody can hand out passes, block a device or decide
who creates rooms any more. **If somebody else gets the code,** they can make themselves an owner.

It saves neither the rooms nor the front desk itself. Each room has a backup code of its own, which its creator gets.

## Let friends in

Nobody gets in without a pass or an invite.

- **An invite** leads into one room. Whoever is allowed to invite there makes it, and it also lets a new device into the front desk.
- **A pass** leads to the front desk only. It is for a friend who wants to create rooms, or who gets invites later.

To make a pass, open the page **Front desk** in Alan and choose **Invite people**:

| Choice | Usual | Most |
|---|---|---|
| How many devices | 1 | 50 |
| Valid for | 7 days | 30 days |
| May create rooms | no | |
| Note, which only you see | empty | |

You get a file, a QR code and a link, which all do the same. Send one of them. **Whoever has it can join until it is used up,** so send it to a person or a closed
group, not to a public page. "Withdraw" ends a pass at once; those who came with it stay, and can be blocked one by one.

If only people with a pass should get in, switch off that invites let new devices in, on the same page.

## Look after it

**See how much is used:** in Cloudflare's dashboard, open **Workers & Pages** and choose the front desk, or **Durable Objects** for what it stores. In Alan, the page
"Front desk" shows rooms and devices, with three words instead of a name.

**Update:** when a new version of Alan says so in its release notes, download its source as in step 1.5, and run the same three commands in its
folder `worker`. If you changed `wrangler.jsonc`, make the same changes in the new one first: another address or name there makes a second, empty front desk. Rooms and
owner stay. Sometimes an old Alan and a new front desk do not understand each other; then friends see "Please update Alan".

**Use your own domain,** if you have one at Cloudflare. Decide this before the first deployment, because the address is part of every invite. In
`worker\wrangler.jsonc`:

```jsonc
"workers_dev": false,
"routes": [{ "pattern": "desk.example.com", "custom_domain": true }]
```

**Take back Wrangler's access** when you are done: `npx wrangler logout`. The next update asks you to sign in again.

## What does not work yet

- **Moving to another address or another Cloudflare account.** Each room is tied to the address and the key of its front desk, and the key cannot be taken out of
  Cloudflare. You would set up a new one, make the rooms anew, and invite everybody again.
- **Restoring it.** There is no backup of what it stores. If the account or the storage is deleted, every room has to be made anew, also with all backup codes at
  hand.
- **Hosting it anywhere but at Cloudflare.**

## Delete it

This ends all rooms on it, for everybody, and cannot be undone. Tell your friends first. Those who know each other can still play for up to a month, until
their lists run out, but nobody new can join.

In the folder `worker`:

```powershell
npx wrangler delete
```

Then look in the dashboard: the front desk must be gone from **Workers & Pages**, and its storage from **Durable Objects**. Cloudflare's documentation does not say
clearly whether the first always takes the second along. After that you can also close the account.

## When it does not work

| What you see | What helps |
|---|---|
| `wrangler` asks you to sign in again and again | Close other windows of Cloudflare's sign-in, and run `npx wrangler login` once more |
| The setup link is refused | The hour is over, or somebody used it. Deploy again; if there is no new link, there is an owner already |
| A pass is refused | Wrong, used up, expired and withdrawn passes all get the same answer. Make a new one |
| Nobody can join, but games go on | Perhaps the free quota of the day is used up. Look at the usage, and wait until midnight UTC |
| Alan says that the front desk isn't the one it used to be | The storage was deleted, or it was deployed under another name |
