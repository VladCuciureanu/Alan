# Security

What others can see when you use [Alan](../README.md), and what he does not do. Nobody independent has checked any of it.

Connections are encrypted from PC to PC, and each PC checks the signed lists itself. For `https://`, each PC makes a certificate authority of
its own. It is good for `.alan` names only, and trusted by that PC only.

## Who sees what

| Who | Can see |
|---|---|
| The front desk and its host | Which devices share a room, who may change it, who is connected, and when a device was last there; no names of people, rooms or games |
| Cloudflare, where it runs | The same, and the internet address of everybody who connects to it |
| A relay, used when no direct way is found | Which devices exchange how much data and their internet addresses, not the content |
| The members of your rooms | Your internet address, your name there, and the ports that you open for them |

## What Alan does not do

- He does not hide you. He is no VPN for the internet, and your other traffic goes its usual way.
- He does not make a game safe: whoever may join a room can attack the games opened there.
- Windows cannot tell you who made the installer, because it is not signed with a paid certificate.
- Without a relay of your own, Alan uses the free ones of [iroh](https://docs.iroh.computer/concepts/relays), which are meant for development and
  promise neither uptime nor speed.

[SECURITY.md](../SECURITY.md) says how to report a hole. The exact rules are in [the design](design.md).
