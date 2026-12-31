# Building

How to build the installer of [Alan](../README.md) from the sources, and run the tests. You need 64-bit Windows, Git, Rust, and Node 22.19 or newer.
Everything runs in PowerShell, in the root of the repository.

```powershell
git clone https://github.com/VladCuciureanu/Alan.git
Set-Location Alan
npm ci --prefix app
installer\build.ps1 -Wintun (installer\get-wintun.ps1 -Out target\wintun) -AllowDownload
```

The installer is then in `target\installer`. `get-wintun.ps1` fetches the network driver from [its makers](https://www.wintun.net), once: the next
time, give `-Wintun target\wintun\wintun.dll`. `-AllowDownload` lets the build fetch NSIS, the program that makes the installer.

An Alan that you build like this never looks for updates. [Updates](updates.md) tells how a release is made.

## Tests

The window comes first, because it is packed into `Alan.exe`:

```powershell
npm run build --prefix app
cargo test --workspace --features custom-protocol
npm test --prefix app
npm ci --prefix front-desk
npm test --prefix front-desk
```

Windows may ask about its firewall during the second command, because the tests of relays listen on all addresses. [AGENTS.md](../AGENTS.md) lists the longer tests, with containers
and in a virtual machine.
