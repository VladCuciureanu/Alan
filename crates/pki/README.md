# alan-pki

The certificates behind `https://my-game.treehouse.alan`. Every Alan makes an authority of its own for the PC it runs on, and nobody has to
look after it. It can only vouch for names under `.alan`: the limit is part of the root certificate itself, so browsers refuse anything
else, even if its key is stolen.

This is a library without files or network. `service/src/authority.rs` keeps the authority on Windows, and `crates/net/src/https.rs` uses it.

| What | Where it is | How long |
|---|---|---|
| Root certificate, public | On that PC, which is the only one that trusts it | 10 years |
| The root's key | Nowhere: it signs once and is thrown away | |
| Issuing certificate and its key (**secret**) | On that PC, for the part of Alan with rights only | As long as the root |
| A site's key (**secret**) | In the gateway's memory, new at each start | |
| A site's certificate | One for each player, made by the player's own PC | 14 days, renewed every day |

## Limits

- Only DNS names under `alan`, no IPv4 or IPv6 address, servers only (no program signing, no e-mail). The issuing certificate cannot
  create further authorities.
- A kind of name that a certificate does not mention would be allowed without limit. So e-mail addresses and URIs are
  permitted only at `invalid`, a domain that never exists.
- OpenSSL ignores the "servers only" of an authority when it checks program signatures. Windows and Go respect it.
- Nothing can be withdrawn, and nothing needs to be: a stolen issuing key is good only against the PC that it was stolen from.
  Uninstalling Alan ends the trust.

## Tests

    cargo test -p alan-pki -- --include-ignored

This checks good and deliberately bad certificates with rustls, OpenSSL, Go, NSS and a real Firefox (in the container
`alan-pki-verify`, without network), and Windows' own verifier. The Windows test keeps the root in memory and adds nothing to
a certificate store. Without `--include-ignored`, Docker and .NET are not needed.
