# Alan

A Windows app that puts friends on a private network of their own. LAN games find each other as if everybody were in one house, and a
game's website can open under a name such as `https://my-game.treehouse.alan`. One button switches it on and off.

**Work in progress.** It is made for 64-bit Windows 11, the only system it was tried on. Nobody independent has checked its security, see [Security](#security).

## Start

**A friend invited you:**

1. Get the installer, `Alan_<version>_x64-setup.exe`, from the Releases page of this repository, and only from there.
2. Start it. Windows says that it does not know the publisher, because Alan has no paid certificate for signing programs. Choose
   "More info" and "Run anyway" if you trust where you got it.
3. Type the name that your friends call you, and paste the invite link or drop the invitation file.
4. Press the power button. Off, closed or restarted means not connected.

**You want to invite friends:** a group needs one *front desk*, a small service on a free Cloudflare account that keeps the lists of who is in
which room. Join a friend's with a pass, or [host your own](docs/hosting.md). Then create a room and send each friend an
invite. Playing itself does not go through the front desk.

## Use

- **Host a game:** open its port for one room. Members of that room reach this port and nothing else on your PC.
- **A game in Docker:** a [gateway](gateway/README.md) makes it a member of a room, so it can stay up without anybody's Alan.
- **Updates:** Alan shows when there is a new version and installs it after a click.

## Security

Connections are encrypted from PC to PC, and each PC checks the signed lists itself. For `https://`, each PC makes a certificate authority of its own. It is
good for `.alan` names only, trusted by that PC only.

| Who | Can see |
|---|---|
| The front desk and its host | Which devices share a room, who may change it, who is connected, and when a device was last there; no names of people, rooms or games |
| Cloudflare, where it runs | The same, and the internet address of everybody who connects to it |
| A relay, used when no direct way is found | Which devices exchange how much data and their internet addresses, not the content |
| The members of your rooms | Your internet address, your name there, and the ports that you open for them |

What Alan does not do:

- He does not hide you. He is no VPN for the internet, and your other traffic goes its usual way.
- He does not make a game safe: whoever may join a room can attack the games opened there.
- There was no independent audit, and Windows cannot tell you who made the installer.
- Without a relay of your own, Alan uses the free ones of [iroh](https://docs.iroh.computer/concepts/relays), which are meant for development and
  promise neither uptime nor speed.

Found a hole? [SECURITY.md](SECURITY.md) says how to report it without telling everybody.

## Build

Needs Rust, Node 22.19 or newer, and `wintun.dll` for amd64 from [its makers](https://www.wintun.net). In this folder:

```powershell
npm ci --prefix app
installer\build.ps1 -Wintun <path of wintun.dll> -AllowDownload
```

The installer is then in `target\installer`. `-AllowDownload` lets the build fetch NSIS, the program that makes it.
Tests: `cargo test --workspace`, and `npm ci` and `npm test` in `front-desk`.

## Read more

| Page or folder | About |
|---|---|
| [docs/hosting.md](docs/hosting.md) | Host a front desk |
| [gateway/](gateway/README.md) | Put a game or website from Docker into a room |
| [docs/design.md](docs/design.md) | The exact contract between the parts: keys, documents, messages |
| [docs/updates.md](docs/updates.md) | Releases, and how updates are checked |
| `crates/`, `service/`, `app/` | Rooms and network, the Windows service, the window |
| `front-desk/`, `tests/` | The front desk, tests with containers |

## Credits

The network is [iroh](https://www.iroh.computer), the adapter [Wintun](https://www.wintun.net), the window [Tauri](https://tauri.app), and the font
[Hanken Grotesk](https://github.com/marcologous/hanken-grotesk). [THIRD-PARTY.md](THIRD-PARTY.md) lists everything with its licence.

## License

[AGPL-3.0](LICENSE), with [a permission](LICENSE-EXCEPTION.md) to pass on Wintun with it.
