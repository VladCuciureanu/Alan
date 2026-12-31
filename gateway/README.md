# Gateways

A gateway puts one game into one room of [Alan](../README.md). It is a container with a device of its own in Alan, and it passes on a fixed
list of things. It reaches only these, and offers players nothing else.

**A game's gateway belongs to the game's own Docker project.** [GUIDE-FOR-AGENTS.md](GUIDE-FOR-AGENTS.md) has every step for that, with files to
copy, written so that a coding agent can follow it too. The folder `private` here is a finished gateway for one website, for example a book server of
your own, see "One website".

The examples use a made-up game, `my-game`. Its server listens on port 47624, and its website is `https://my-game.treehouse.alan`.

`GAME_PORTS` lists what a game needs, separated by commas:

| Entry | Players use | The game has |
|---|---|---|
| `11000` or `11011-11013` | the same ports by TCP | |
| `11100=11000` | 11100 by TCP | 11000 |
| `47624/udp`, also with `-` or `=` | the same port by UDP | |

A game that uses both on one port gets both: `47624,47624/udp`. By UDP the game sees another port of the gateway for each player's
program, and it keeps that port until neither side has sent anything for two minutes. One player can have 64 such connections per port.
Datagrams larger than 1122 bytes cross Alan in pieces, and arrive whole or not at all.

Inside are up to three programs, each as a user of its own:

- The guard (`guard.sh`, root) closes the network before anything else starts, creates the network adapter, starts the others, and
  sets the one address that `alan` asks for, if it is in 10.213.0.0/16. It listens on nothing.
- `alan gateway` holds the device's key and talks to the internet. It has no rights over the network.
- Caddy, only if there is a `Caddyfile`, passes on websites. It listens inside the container only, so all players come through Alan, which allows each
  of them 64 connections per port. It passes on WebSockets, but no other `Upgrade` and no `CONNECT`.

If one of them ends, all end, and Docker starts the container again. Its files are read-only, and it publishes one UDP port.

**If somebody took over one of them,** he could reach:

| | Internet | The game | This PC, home network, Tailscale, other containers, IPv6 | Can read |
|---|---|---|---|---|
| `alan` | all of IPv4, TCP and UDP | the ports in `GAME_PORTS`, each by its own protocol | nothing | the device's key, the invite, and what browsers send |
| Caddy | only DNS questions | the web servers in `BACKENDS` | nothing | what browsers send |
| the guard | everything | everything on its network | everything, because it can remove the rules | what both can read, because it can become either |

`alan` and Caddy also reach each other's open ports inside the container, and `alan` can send to the members of its room.

**What it does not protect from:**

- A hole in the Linux kernel, or in the guard. The guard reads only its settings, the answers of Docker's name server, and that one address.
- Anything sent out to the internet: `alan` needs it for players and relays, and names can be looked up by all three.
- Your router's public address counts as internet. What you forward there is as reachable as for any stranger.
- Holes in the game itself: whoever may play reaches the game's ports, and so does a gateway that was taken over.

**A front desk or relay on this PC** is closed too, like everything here. For tests, open exactly one address and port for `alan` with
`ALLOW_LOCAL` in `.env`, such as `tcp:192.168.65.254:8795` (the address of `host.docker.internal`). It is empty by default. While it is set,
a gateway that was taken over reaches that port, and the log says so at each start.

## One website

This puts one website into a room, without a project around it. A room with nobody else in it makes a website for your own devices only.

1. **Network.** Only the container with the website may be on it, never a database:

       docker network create --internal alan-books

2. **Room and invite.** Create a room in the app and copy an invite link.
3. **Settings.** Copy the folder `private` to a new one beside it, and in that `.env.example` to `.env`. Each copy has its own `LABEL`, `ALAN_PORT` and `GAME_NETWORK`.
   The invite goes to `ALAN_JOIN`.
4. **Router.** Forward the UDP port `ALAN_PORT` to this PC, same port outside and inside. Every gateway has its own. Without this it
   still works, but often through a relay and slower. The gateway finds and announces the home address by itself (`ALAN_EXTERNAL=auto`).
   A fixed address can stand there instead; several are separated by commas. With this PC's address at home, e.g. `auto,192.168.1.10`,
   this PC and others at home connect directly even if the router does not lead its public address back inside.
   If the provider shares one public address between customers (CGNAT), forwarding on the router is not enough: see "A shared public address".
5. **Start,** in the folder with the `.env`:

       docker compose up -d --build

6. When the app shows the gateway in the room, empty `ALAN_JOIN` in `.env`. The invite is used up. The device's key is in the volume
   `alan-gateway-<LABEL>_state`: **do not delete it,** or the gateway gets a new address.
7. **Name.** The gateway is `<LABEL>.<room>.alan` by itself. For another name, add one in the room's settings, for the gateway's device. `SITE` in `.env` must be the
   same name.

The gateway's address is the one that starts with `10.213.`:

    docker compose exec gateway hostname -I

## Certificates

Websites open with `https://`, and nobody has to do anything for it. The gateway makes a key at each start, and every player's own Alan certifies
it on the player's PC, for the names that lead to this gateway. Only that PC trusts the certificate. [docs/design.md](../docs/design.md#certificates) has the details.

- `alan` ends the encryption of `https://` and speaks plain HTTP with Caddy, inside the container.
- Both sides need Alan 0.5 or newer. With an older one on either side, games work and `https://` does not.
- Firefox may have to be started again once after Alan was installed.

## A shared public address

Some providers share one public address between customers. They pass on what arrives at a port only while this side
keeps it open. `alan-port` (`crates/port`) does that on Windows: every 5 seconds it asks one of two STUN servers under which address they see its
port, and writes that into a file. The gateway reads the file and announces the address. Players' traffic does not go through `alan-port`:

    player -> provider, e.g. port 33662 -> router, 23410 -> this PC, 23420 -> gateway
    alan-port, from port 23410 -> router -> provider: keeps the way open

It has to be a program on Windows, because Docker Desktop uses another outside port for every destination. And it needs a port of its own,
because Docker holds the gateway's.

1. Router: forward UDP 23410 to this PC's port 23420. Each gateway has such a pair of its own.
2. In `.env`: `ALAN_EXTERNAL=file:/external/address,192.168.1.10` with this PC's address at home, and `PORT_FOLDER=C:/gateways/my-game/port`
   (`ALAN_PORT_FOLDER` in the guide's files).
3. Build it, put it where it can stay, and start it with Windows, in the root of this repository:

       cargo build --release -p alan-port
       New-Item -ItemType Directory -Force C:\gateways\alan-port
       Copy-Item target\release\alan-port.exe C:\gateways\alan-port
       powershell -ExecutionPolicy Bypass -File crates\port\start-with-windows.ps1 -Program C:\gateways\alan-port\alan-port.exe "23410=C:\gateways\my-game\port\address"

   For several gateways, name all of them in the last line: it replaces the list from before.

If Windows asks whether alan-port may be reached from networks, choose Cancel: it only needs answers to its own questions.
It runs at Windows' low trust level and can write only into those folders. If `address` is missing there, the port is not reachable, and
players come through a relay. This works only where the provider lets everybody answer to an open port (a "full cone").
