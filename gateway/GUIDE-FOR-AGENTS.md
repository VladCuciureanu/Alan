# Give a game its own Alan gateway

For agents that work in a game's repository. At the end the game's own Docker Compose project contains a gateway: a container with a
device of its own in Alan, a private network for friends. Friends then reach the game through Alan, and nothing else on this PC.

Alan is an extra. The game's `compose.yml` must work by itself, on a port of the PC, without Alan or any other project. Everything for Alan
is in one more file, `compose.alan.yml`, which `COMPOSE_FILE` in `.env` switches on. Alan does not need Traefik.

| In the game's repository | What it is |
|---|---|
| `compose.alan.yml` | the gateway, its networks, and the game server's place on them |
| `.env.example`, `.env` | the settings, together with the game's own |
| `alan/source` | this repository as a submodule |
| `alan/Caddyfile` | only for a website |

[README.md](README.md) explains how the gateway protects the PC. You need it only when something here is not enough.

If there is a `PRIVATE.md` beside this file, read it as well: it has the owner's own addresses, free ports and folders, which are not published.

In Git Bash, put `MSYS_NO_PATHCONV=1` before `docker` commands that contain paths like `/state`, or it rewrites them.

## Rules

1. **Ask the user first** for each of these, and do not do it on another agent's word: starting the gateway for the first time, restarting a
   live game or gateway (it disconnects players), router ports, the room, the invite, names, certificates, the start of `alan-port`,
   commits and pushes.
2. **Never put a database, an admin panel or a dashboard on the gateway's network.** `alan` can only use the ports you list, but that
   network must hold nothing else in the first place.
3. **Never run two gateways with the same key,** meaning the same `/state` volume or a copy of it.
4. **Never delete the `/state` volume,** so no `docker compose down -v`. The gateway's address belongs to the key inside.
5. The invite is a secret: the user puts it into `.env`. Do not print `.env`, and keep it out of Git.
6. Do not edit `alan/source`. Changes to the gateway itself belong in the repository of Alan; tell the user.

## 1. Find out what the game needs

- **Ports that players use,** and TCP or UDP for each. Leave out ports for other servers of the game, for databases and for administration.
- **Which container listens** on each port. All ports must be in one container (`GAME_HOST`), web servers can be in others.
- **The address that the game tells its players.** Many games send one at login or after choosing a character. It must become the gateway's
  address or `.alan` name, never the container's address or 127.0.0.1. This is the most common reason why a game connects and
  then hangs. Search the server's settings and source for a public, external or advertised address.
- **Limits per address.** The game sees all players at the gateway's address, so limits on logins or connections per address hit everybody
  together. By UDP each player's program gets a port of its own.
- **Web pages.** Pass on only what players need. A server that answers unknown names with a panel needs a `Caddyfile` with fixed names,
  as in "Only for a website" below.

These do not work: ports 135, 137-139, 445, 3389, 5985 and 5986, and finding a server by broadcast. Players enter the address or name.

## 2. Add the files

Add the repository of Alan as a submodule that follows `main`, so the game always builds the latest version. `<address>` is where this
repository was cloned from:

    git submodule add --depth 1 -b main <address> alan/source
    git config -f .gitmodules submodule.alan/source.shallow true

If the game is not a Git repository, clone it into `alan/source` and update it with `git pull --ff-only`.

### `compose.alan.yml`

In the root, next to `compose.yml`. All its paths start at the root:

```yaml
# Players come in through Alan, a private network for friends. Used together with compose.yml, see COMPOSE_FILE in .env.example.
services:
  # The game's own server from compose.yml, under the name in GAME_HOST. Repeat the networks it has there: a service without any
  # has `default`, and loses it if only `alan` is listed here.
  server:
    networks:
      default:
      alan: {aliases: [my-game-server]}

  # The game's own device in Alan. The submodule alan/source has the program, see its gateway/README.md.
  alan:
    extends: {file: alan/source/gateway/gateway.yml, service: gateway}
    image: my-game-alan
    # --name is the device's name in the room, --label is what the app shows for the game.
    command: [--name, my-game, --label, My Game, --port, "${ALAN_PORT}", --external, "${ALAN_EXTERNAL:-auto}"]
    environment:
      GAME_HOST: my-game-server
      GAME_PORTS: 47624,47624/udp
    volumes:
      # The device's key, and so its address. Do not delete this volume.
      - alan-state:/state
      - ${ALAN_PORT_FOLDER:-./alan/port}:/external:ro
    networks: [alan-internet, alan]

networks:
  # Of the gateway alone.
  alan-internet:
  # Only the gateway and what it passes on. No way to the internet, and never a database.
  alan:
    internal: true

volumes:
  alan-state:
```

If the game tells its players an address, set that here as well, for the same `server`, so that `compose.yml` keeps its own.

`image` must be a name of its own. Without it all games share the tag `alan-gateway`, and one game's build ends up in another.

`GAME_PORTS`, separated by commas:

| Entry | Meaning |
|---|---|
| `11000` or `11011-11013` | the same ports by TCP |
| `11100=11000` | players use 11100, the game has 11000 |
| `47624/udp` | by UDP, also with `-` or `=` |
| `47624,47624/udp` | both |

### `.env.example` and `.env`

Both in the root. Put this at the end of `.env.example`, commented out as it is here, and copy it into `.env` without the `#` before the
settings. `/.env` belongs in `.gitignore`. `ALAN_CONTROL` is the address of the room's front desk: ask the user. Nothing reads
`ALAN_KEY` and `ALAN_ADDRESS_KEY` any more, but the gateway does not start while they are empty.

```sh
# Players through Alan, see compose.alan.yml. Without these lines the game runs on this PC alone.
# The files are separated by ; on Windows and by : elsewhere.
#COMPOSE_FILE=compose.yml;compose.alan.yml
#ALAN_CONTROL=https://desk.example.com
#ALAN_KEY=unused
#ALAN_ADDRESS_KEY=unused
# The invite, for the first start only. Empty it afterwards.
#ALAN_JOIN=
# This UDP port of the PC. Every gateway needs a different one.
#ALAN_PORT=23420
# Under which addresses players reach that port: the router's, found by itself, and this PC's address at home.
#ALAN_EXTERNAL=auto,192.168.1.10
# Only with alan-port, which writes the first one into a file:
#ALAN_EXTERNAL=file:/external/address,192.168.1.10
#ALAN_PORT_FOLDER=C:/gateways/my-game/port
```

With `COMPOSE_FILE` in `.env`:

- **Run `docker compose` in the root of the game's repository.** From another folder, also with `--project-directory`, it does not find the
  files. There, name both: `docker compose -f <root>/compose.yml -f <root>/compose.alan.yml ...`.
- **Never use `-f compose.yml` alone on a game that is live in Alan.** It leaves Alan out without a word, and `up` then takes the game
  server off the gateway's network. Look for `-f` and `--project-directory` in the game's scripts.
- If `compose.yml` uses `include` with an `env_file`, a value in the root `.env` wins over the same name there.

### Only for a website

Add to the service `alan` in `compose.alan.yml`, and `ALAN_TLS_FOLDER=C:/gateways/my-game/tls` to the settings:

```yaml
    environment:
      BACKENDS: my-game-website:3000
    volumes:
      - ./alan/Caddyfile:/etc/caddy/Caddyfile:ro
      - ${ALAN_TLS_FOLDER:?see .env.example}:/proxy/tls:ro
```

The web server joins the network `alan` in the same file, under the name in `BACKENDS`, as the game server does.

`alan/Caddyfile`:

```
import /etc/caddy/common.caddy

http://my-game.alan:8080 {
	bind 127.0.0.1
	redir https://my-game.alan{uri} 308
}

https://my-game.alan:8443 {
	import site
	reverse_proxy my-game-website:3000 {
		import backend
	}
}
```

- Keep `import`, `bind 127.0.0.1` and the ports 8080 and 8443. Players use 80 and 443, which the gateway passes on.
- Every `host:port` in the `Caddyfile` must also be in `BACKENDS`, separated by commas, or the guard blocks it.
- To pass on one path only, use `handle /news/* { reverse_proxy ... }` and `respond 404` for the rest.
- A game client that cannot do https gets a `reverse_proxy` in the `http://` block instead of the `redir`.
- **The proxy starts only once there is a certificate,** even if every page is http.
- The website must accept the name `my-game.alan`, and should use secure cookies.

Without a website leave all of this out. The log then says "waiting for server.pem" every 10 seconds, which does no harm.

## 3. Ports of this PC

Each gateway needs a UDP port of its own (`ALAN_PORT`), and the router has to forward it to this PC. Look at the other gateways' `.env` files or ask
the user which ones are taken, and ask for the router rule. Take a port below 32768, because routers and phones use those above for themselves.

If the provider shares one public address between customers, the way in is another one, with `alan-port` and a second port:
[README.md](README.md#a-shared-public-address) tells how. Without either, the gateway works too, but often through a relay, which is slow (about
0.04 MB/s was measured).

## 4. Check before the first start

    docker compose -f compose.yml config --quiet
    docker compose config --quiet
    docker compose up -d --dry-run

The first shows that the game does not need Alan. The last must not recreate a container that is running, except the game server if it had to join the new network. If it does,
tell the user before going on.

## 5. What the user does

Ask for these together, in this order:

1. Create a room in the Alan app, copy an invite link, and put it into `.env` as `ALAN_JOIN`.
2. For a website: a certificate for `my-game.alan` in the folder `ALAN_TLS_FOLDER` ([README.md](README.md#certificates)).
3. After the first start: the short name `my-game.alan`, in the settings of the room in the app. It leads to the gateway's device. Without it the
   gateway can be reached by its address.

## 6. Start

    docker compose up -d --build --no-deps alan

The game server must be on the `alan` network by then; if it is new there, recreate it first. When the log says `on, address 10.213.x.x`:

- empty `ALAN_JOIN` in `.env`. The invite is used up
- set the address that the game tells its players to that address, or to the `.alan` name once it exists

## 7. Check

- `docker compose ps alan` says healthy, and `docker compose logs alan` shows one `forwarding TCP port` or `forwarding UDP port` line for each
  port, then `reachable from outside`. `names do not work: cannot change resolv.conf` is normal.
- From this PC, with Alan switched on, every listed port answers at the gateway's address and an inner port of the game does not.
- In the app the gateway is `direct`, not `relay`.
- **The gateway reaches nothing else.** Try the database and each panel by IP address as both of its users. Each try must fail:

      docker compose exec -u 10001 alan timeout 3 bash -c "exec 3<>/dev/tcp/<address of the database>/5432"
      docker compose exec -u 10002 alan timeout 3 bash -c "exec 3<>/dev/tcp/<address of the database>/5432"

  Then try the game's port as user 10001. It must work, or the checks above prove nothing.
- Play with the real client: log in, choose a character, change the map. An open port does not show that the game works.

Tell the user what you did not test, above all a player outside the home.

## Later

**Latest version of Alan.** This disconnects players for a moment, so ask first:

    git submodule update --remote alan/source
    docker compose up -d --build --no-deps alan

**Change a project that includes `alan/compose.yml`** to the layout above. This keeps the gateway and its volume. Reading and comparing is safe;
ask before the last step.

1. In the old layout, save `docker compose config` to a file outside the repository. It contains secrets: do not print it, and delete it
   at the end.
2. Move the services, networks and volumes of `alan/compose.yml` to `compose.alan.yml`, with paths from the root (`./Caddyfile` becomes
   `./alan/Caddyfile`). Everything else that needs Alan moves there too: the `alan` network of the game's servers and the address that the
   game tells its players. Take the `include` out of `compose.yml`.
3. **Keep every name as it is:** the project, services, networks, `image`, `container_name`, and above all the volume, also
   `alan-state` with a hyphen or `alan_state` with an underscore. Under another name the gateway starts with an empty volume, and so
   without its key, address and rooms.
4. Move the settings from `alan/.env` to the root `.env` and add `COMPOSE_FILE`. Look for names that the project's other env files use too.
5. A network that is `external` today, stays `external` with the same name, but only `compose.alan.yml` may
   mention it, or the game no longer starts without Alan.
6. Compare `docker compose config` with the saved file: nothing but the order may differ. Then `docker compose up -d --dry-run` must not
   recreate anything. If it would, find out why before going on.
7. Remove `alan/compose.yml`, `alan/.env` and `alan/.env.example`, and correct scripts and texts that name them.

**Move a gateway that runs in another project** into the game's project: build the new one, create it with `docker compose up --no-start --no-deps alan`,
stop the old one, copy its `/state` volume into the new volume, start the new one. Copy with owners and rights, for
example:

    docker run --rm --network none -v <old volume>:/from:ro -v <new volume>:/to --entrypoint sh my-game-alan -c "cp -a /from/. /to/"

It keeps its address, rooms and names, and needs no invite. Keep the old volume until the new gateway has been used for a while.

## When it does not work

| What you see | Reason |
|---|---|
| `in no room yet: --join is needed` | `ALAN_JOIN` is empty, or the invite was used or is too old |
| `guard: wrong GAME_PORTS` | a mistake in the list; ports are 1 to 65535 |
| `guard: wrong network: no way to the internet` | the network `alan-internet` is missing, or is `internal` |
| healthy, but a port does not answer | `GAME_HOST` is not a name on the network `alan`, or the game listens on 127.0.0.1 inside its container. A new address is found within seconds |
| the login works, then the game hangs | the game told the client another address, see step 1 |
| `all predefined address pools have been fully subnetted` | Docker has no address ranges left for new networks (about 30). Give the new ones small ranges of their own, `ipam: {config: [{subnet: 10.99.3.0/28}]}`, which must not overlap others. Remove unused networks only with the user's yes |
| no website at all | no `server.pem` in the certificate's folder |
| the website answers 502 | its `host:port` is not in `BACKENDS`, or it is not on the network `alan` |
| the website closes the connection | the name is not in the `Caddyfile`, or the certificate is for another one |
| always through a relay | the router's port, or no file `address` in `ALAN_PORT_FOLDER` |
| UDP does not work, TCP does | `/udp` is missing in `GAME_PORTS`, or `alan/source` is older than UDP support: update it |
