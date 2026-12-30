# Alan

An app with one big power button that puts friends on a private network: LAN games find each other, and private games open
under names such as `https://mygame.alan`. For personal, non-commercial use. Work in progress.

- [PLAN.md](PLAN.md): what it does, why it is built this way, and the order of work
- [DESIGN.md](DESIGN.md): the exact contract between the parts

| Folder | Part |
|---|---|
| `crates/core` | Rooms, invites, signed documents, packet filter, names |
| `crates/net` | The network itself |
| `crates/pki` | Certificates for `.alan` |
| `app` | The window |
| `worker` | Submodule `alan`: the front desk, a mailbox for the rooms' lists, on Cloudflare |
| `prototype` | Submodule `alan` |

Clone with `git clone --recurse-submodules`. Tests: `cargo test --workspace`, and `npm ci; npm test` in `worker`.
