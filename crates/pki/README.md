# alan-pki

Issues the certificates behind `https://my-game.treehouse.alan`. Its authority can only vouch for names under `.alan`: the limit
is part of the root certificate itself, so browsers refuse anything else, even if a key is stolen.

Only whoever runs `https://` sites in Alan needs this, for friends who agree to trust the root. The public installer contains no root.
Commands run in the root of the repository; `C:\alan-ca` and `C:\gateways` stand for folders of your choice.

| File | What it is | Where it belongs |
|---|---|---|
| `root.crt` | Root certificate, public, 10 years | In an installer for these friends, `-RootCertificate` of `installer\build.ps1` |
| `root.key` | Root key, **secret** | In a password manager, nowhere else |
| `intermediate.pem` | Key (**secret**) and certificate that sign day to day, 2 years | On the owner's PC |
| `server.pem` | One server's key (**secret**), certificate and intermediate, 90 days | With that server |

Keep the folder outside of any Git repository. Files with a key can be read by you, SYSTEM and Administrators only.

## Once

    cargo build --release -p alan-pki
    target\release\alan-pki.exe init C:\alan-ca

1. Save `C:\alan-ca\root.key` in a password manager as a file, open it there once to check, then delete it from the PC.
2. Give `C:\alan-ca\root.crt` to the installer. Compare the SHA-256 that `alan-pki show C:\alan-ca` prints.
3. Write the list of servers, for example `C:\alan-ca\servers.txt`. Folders may be relative to the list:

       # name[, name...] = folder for server.pem
       my-game.treehouse.alan = C:\gateways\my-game\tls
       books.home.alan, library.home.alan = C:\gateways\books\tls

4. Issue them all:

       target\release\alan-pki.exe renew-all --dir C:\alan-ca --list C:\alan-ca\servers.txt

`issue --dir C:\alan-ca --name my-game.treehouse.alan --out C:\gateways\my-game\tls` does the same for a single server, and always
replaces the `server.pem` there.

Names are `<entry>.<room>.alan`, in lower case. There are no wildcards: a server gets exactly the names
it needs. International names (`xn--`) are refused, because they can imitate others.

**For the server:** give it `server.pem` as certificate and as key. In Docker, mount the folder and not the file, or the
container keeps seeing the old one.

## Renewal

- **Servers, every 90 days:** run `renew-all` at least once a month. It replaces what has less than 30 days left, or whose
  names or intermediate changed, always with a new key, and prints what it changed. A file is replaced as a whole or not
  at all. If one fails, the others are still renewed and the command ends with an error. Restart or reload the servers
  that it lists. Friends notice nothing.
- **Intermediate, every 2 years:** the tool reminds you from 120 days before the end. Save `root.key` from the password manager to a
  file, then run the two commands below and delete the file. Friends notice nothing.

      target\release\alan-pki.exe intermediate --dir C:\alan-ca --root-key C:\alan-ca\root.key
      target\release\alan-pki.exe renew-all --dir C:\alan-ca --list C:\alan-ca\servers.txt

- **Root, every 10 years:** a new root, as below. Start a year before the end.

`alan-pki show <folder or file>` shows names, last day, serial number and fingerprint.

## Lost or stolen

Browsers do not ask anybody whether a certificate of a private authority was withdrawn. A stolen key therefore works
until its certificate ends, or until the root is gone from every PC.

| What | Lost | Stolen |
|---|---|---|
| `server.pem` | `issue` again | `issue` again, so that the server has a new key. The thief can pose as that one server for up to 90 days. If that matters: new root |
| `intermediate.pem` | `intermediate`, then `renew-all` | **New root.** A new intermediate alone does not stop the old one, which works for up to 2 years |
| `root.key` | Everything works until the intermediate ends. Make a new root before that | **New root,** at once |

A thief can pose as a `.alan` site, but not as a bank or any other website, and cannot sign programs for Windows. To use it
against a friend, he must also get between that friend and the server; Alan's own encryption is in the way there.

**New root:**

1. `init` in a new folder, and `root.key` into the password manager as above.
2. Publish an app version that installs the new `root.crt` **and removes the old one**. After a loss, not a theft, the old
   one may stay until everybody has updated.
3. `renew-all` with the new folder. The servers now need the new root, so friends without the update see a warning.
4. Delete the old folder and the old key in the password manager.

## Limits

- Root and intermediate: only DNS names under `alan`, no IPv4 or IPv6 address, servers only (no program signing, no
  e-mail). The intermediate cannot create further authorities.
- A kind of name that a certificate does not mention would be allowed without limit. So e-mail addresses and URIs are
  permitted only at `invalid`, a domain that never exists.
- OpenSSL ignores the "servers only" of an authority when it checks program signatures. Windows and Go respect it.

## Tests

    $env:CARGO_TARGET_DIR = "$PWD\target\pki"
    cargo test -p alan-pki -- --include-ignored

This checks good and deliberately bad certificates with rustls, OpenSSL, Go, NSS and a real Firefox (in the container
`alan-pki-verify`, without network), and Windows' own verifier. The Windows test keeps the root in memory and adds nothing to
a certificate store. Without `--include-ignored`, Docker and .NET are not needed.
