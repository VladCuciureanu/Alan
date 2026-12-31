# Alan

A private network for friends with one power button, for Windows. The [README](README.md) has the rest, and [docs/design.md](docs/design.md) is the contract between the parts.

## Commands

- Before everything in Rust: `npm ci` and `npm run build` in `app`, because the window is packed into `Alan.exe`
- Rust: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --features custom-protocol -- -D warnings`, `cargo test --workspace --features custom-protocol`
- Window, in `app`: `npm test` and `npm run test:window`
- Front desk, in `front-desk`: `npm run typecheck` and `npm test`
- Devices with a real front desk: see the job `front-desk` in `.github/workflows/ci.yml`
- Containers, with Docker: `python tests/run.py` tries to break into a PC with Alan, `python gateway/test.py` tries the gateways. Each takes minutes; `clean` removes what is left
- Installer in a virtual machine: the first lines of `installer/test-admin.ps1` say how
- Installer and releases: [docs/updates.md](docs/updates.md)

## Rules

- One repository, one version. A change of the contract goes into `docs/design.md` and all parts in the same commit.
- `front-desk` must run without the rest of the repository, because people host it alone.
- Alan is "he" in English texts. Every text of the window exists in English and Romanian.
- Nothing costs money, for the owner or for friends. Traffic never goes through Cloudflare.
- Names are always `<name>.<room>.alan`, so that two rooms cannot want the same one.
- CI runs on GitHub, because updates run with admin rights on friends' PCs. Every change is tested.
- The key that signs updates never goes into the repository or GitHub's secrets: whoever has it can run programs on every friend's PC.
- After a change of dependencies: `node installer/third-party.mjs`, and commit `THIRD-PARTY.md`. CI fails without it.

## Traps

- The tests of `crates/net` for relays listen on all addresses, so Windows asks about its firewall. Skip them on a PC that somebody uses.
- `tests/front-desk.mjs` starts in the root, not in `front-desk`.
- An Alan that is installed holds the app's identifier. Tests beside it need `TAURI_CONFIG='{"identifier":"alan.app.test"}'`.

## Leave alone

- `THIRD-PARTY.md` and the vectors for the front desk's tests are written by programs.
