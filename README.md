# Alan

[![License](https://img.shields.io/github/license/VladCuciureanu/Alan)](LICENSE) [![Release](https://img.shields.io/github/v/release/VladCuciureanu/Alan)](https://github.com/VladCuciureanu/Alan/releases/latest)

A Windows app that puts friends on a private network of their own. LAN games find each other as if everybody were in one house, and a
game's website can open under a name such as `https://my-game.treehouse.alan`. One button switches it on and off.

<p align="center">
  <img src="docs/images/window.png" width="312" alt="Alan's window, switched on. The room treehouse has a server and four friends, three of them online, with the games they host and how far away each one is.">
</p>

Alan is a work in progress. He has only been tried on 64-bit Windows 11, and nobody independent has checked his security. The friends in the picture are invented.

## Start

You need an invite from a friend. Without one, see [Use](#use).

1. Download `Alan_<version>_x64-setup.exe` from the [latest release](https://github.com/VladCuciureanu/Alan/releases/latest), and only from there.
2. Start it. Windows says that it does not know the publisher, because Alan has no paid certificate for signing programs. Choose
   "More info" and "Run anyway" if you trust where you got it.
3. Type the name that your friends call you, and paste the invite link or drop the invitation file.
4. Press the power button. It lights up, and the room shows who is online.

When Alan is off or closed, or the PC has restarted, you are not connected.

## Use

To invite friends, your group needs one front desk: a small service on a free Cloudflare account that keeps the lists of who is in which
room. Join a friend's with a pass, or [host your own](docs/hosting.md). Then create a room and send each friend an invite. The games
themselves do not go through the front desk.

To host a game, open its port for one room. Its members reach this port and nothing else on your PC. A game that runs in Docker can be a
member of the room itself, through a [gateway](gateway/README.md), and then stays up without anybody's Alan.

When there is a new version, Alan shows it and installs it after a click.

## Read more

| Page or folder | About |
|---|---|
| [Security](docs/security.md) | What others can see, and what Alan does not protect |
| [Hosting](docs/hosting.md) | Your own front desk, step by step |
| [Gateways](gateway/README.md) | A game or website from Docker in a room |
| [Building](docs/building.md) | The installer and the tests |
| [Design](docs/design.md) | The contract between the parts: keys, documents, messages |
| [Updates](docs/updates.md) | How a release is made, and how Alan checks it |
| `app/`, `service/`, `crates/` | The window, the Windows service, and the network and rooms |
| `front-desk/`, `tests/` | The front desk, and tests with containers |

[SECURITY.md](SECURITY.md) says how to report a hole without telling everybody.

## Credits

The network is [iroh](https://www.iroh.computer), the adapter [Wintun](https://www.wintun.net), the window [Tauri](https://tauri.app), and the font
[Hanken Grotesk](https://github.com/marcologous/hanken-grotesk). [THIRD-PARTY.md](THIRD-PARTY.md) lists everything with its license.

## License

[AGPL-3.0](LICENSE), with [a permission](LICENSE-EXCEPTION.md) to pass on Wintun with it.
