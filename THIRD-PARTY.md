# Work by others in Alan

Everything in the installer that others made. Written by `node installer/third-party.mjs`; do not change it by hand. The installer puts the texts of
the licences beside the program, as `THIRD-PARTY.txt`.

| Part | What it is | Licence |
|---|---|---|
| Wintun | the network driver, `wintun.dll`, unchanged and signed by WireGuard LLC | its makers' [own licence for the finished file](https://git.zx2c4.com/wintun/plain/prebuilt-binaries-license.txt) |
| NSIS | the program that installs, from Tauri | [zlib/libpng, and CPL-1.0 with an exception for its LZMA part](https://nsis.sourceforge.io/License) |
| nsis_tauri_utils | a helper of that program | [MIT or Apache-2.0](https://github.com/tauri-apps/nsis-tauri-utils) |
| Microsoft WebView2 loader | linked into `Alan.exe`. WebView2 itself is part of Windows and is not in the installer | [Microsoft's BSD-style licence](https://www.nuget.org/packages/Microsoft.Web.WebView2) |
| Rust standard library | linked into both programs | [MIT or Apache-2.0](https://github.com/rust-lang/rust/blob/master/COPYRIGHT) |

**Wintun** is not free software. It may be passed on only unchanged, together with a program that uses it through its public interface, and only for
lawful purposes. Whoever builds an installer from this repository gets the file from [its makers](https://www.wintun.net) and accepts that licence.

**MPL-2.0** covers a few of the crates below. They are used unchanged, and their source is at the addresses in the table.

## Crates and packages

| Name | Version | Licence |
|---|---|---|
| [@fontsource-variable/hanken-grotesk](https://www.npmjs.com/package/@fontsource-variable/hanken-grotesk) | 6.0.1 | OFL-1.1 |
| [@tauri-apps/api](https://www.npmjs.com/package/@tauri-apps/api) | 2.13.0 | Apache-2.0 OR MIT |
| [aead](https://crates.io/crates/aead) | 0.6.1 | MIT OR Apache-2.0 |
| [aes](https://crates.io/crates/aes) | 0.9.4 | MIT OR Apache-2.0 |
| [aes-gcm](https://crates.io/crates/aes-gcm) | 0.11.1 | Apache-2.0 OR MIT |
| [aho-corasick](https://crates.io/crates/aho-corasick) | 1.1.5 | Unlicense OR MIT |
| [alloc-no-stdlib](https://crates.io/crates/alloc-no-stdlib) | 3.0.0 | BSD-3-Clause |
| [alloc-stdlib](https://crates.io/crates/alloc-stdlib) | 0.3.0 | BSD-3-Clause |
| [anstream](https://crates.io/crates/anstream) | 1.0.1 | MIT OR Apache-2.0 |
| [anstyle](https://crates.io/crates/anstyle) | 1.0.15 | MIT OR Apache-2.0 |
| [anstyle-parse](https://crates.io/crates/anstyle-parse) | 1.0.1 | MIT OR Apache-2.0 |
| [anstyle-query](https://crates.io/crates/anstyle-query) | 1.1.6 | MIT OR Apache-2.0 |
| [anstyle-wincon](https://crates.io/crates/anstyle-wincon) | 3.0.12 | MIT OR Apache-2.0 |
| [anyhow](https://crates.io/crates/anyhow) | 1.0.105 | MIT OR Apache-2.0 |
| [arc-swap](https://crates.io/crates/arc-swap) | 1.9.5 | MIT OR Apache-2.0 |
| [arrayvec](https://crates.io/crates/arrayvec) | 0.7.9 | MIT OR Apache-2.0 |
| [asn1-rs](https://crates.io/crates/asn1-rs) | 0.7.2 | MIT OR Apache-2.0 |
| [async-channel](https://crates.io/crates/async-channel) | 2.5.0 | Apache-2.0 OR MIT |
| [async-task](https://crates.io/crates/async-task) | 4.8.0 | Apache-2.0 OR MIT |
| [atomic-waker](https://crates.io/crates/atomic-waker) | 1.1.2 | Apache-2.0 OR MIT |
| [backon](https://crates.io/crates/backon) | 1.7.1 | Apache-2.0 |
| [base16ct](https://crates.io/crates/base16ct) | 1.0.0 | Apache-2.0 OR MIT |
| [base64](https://crates.io/crates/base64) | 0.22.1 | MIT OR Apache-2.0 |
| [base64](https://crates.io/crates/base64) | 0.23.1 | MIT OR Apache-2.0 |
| [base64ct](https://crates.io/crates/base64ct) | 1.8.3 | Apache-2.0 OR MIT |
| [bitflags](https://crates.io/crates/bitflags) | 2.13.2 | MIT OR Apache-2.0 |
| [blake3](https://crates.io/crates/blake3) | 1.8.9 | CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception |
| [block-buffer](https://crates.io/crates/block-buffer) | 0.12.3 | MIT OR Apache-2.0 |
| [blocking](https://crates.io/crates/blocking) | 1.7.0 | Apache-2.0 OR MIT |
| [brotli](https://crates.io/crates/brotli) | 9.1.6 | BSD-3-Clause AND MIT |
| [brotli-decompressor](https://crates.io/crates/brotli-decompressor) | 6.4.2 | BSD-3-Clause/MIT |
| [bytes](https://crates.io/crates/bytes) | 1.12.2 | MIT |
| [cfb](https://crates.io/crates/cfb) | 0.14.0 | MIT |
| [cfg-if](https://crates.io/crates/cfg-if) | 1.0.5 | MIT OR Apache-2.0 |
| [chacha20](https://crates.io/crates/chacha20) | 0.10.2 | MIT OR Apache-2.0 |
| [chrono](https://crates.io/crates/chrono) | 0.4.46 | MIT OR Apache-2.0 |
| [cipher](https://crates.io/crates/cipher) | 0.5.3 | MIT OR Apache-2.0 |
| [clap](https://crates.io/crates/clap) | 4.6.10 | MIT OR Apache-2.0 |
| [clap_builder](https://crates.io/crates/clap_builder) | 4.6.10 | MIT OR Apache-2.0 |
| [clap_lex](https://crates.io/crates/clap_lex) | 1.1.2 | MIT OR Apache-2.0 |
| [cmov](https://crates.io/crates/cmov) | 0.5.4 | Apache-2.0 OR MIT |
| [cobs](https://crates.io/crates/cobs) | 0.3.0 | MIT OR Apache-2.0 |
| [colorchoice](https://crates.io/crates/colorchoice) | 1.0.6 | MIT OR Apache-2.0 |
| [concurrent-queue](https://crates.io/crates/concurrent-queue) | 2.5.0 | Apache-2.0 OR MIT |
| [const-oid](https://crates.io/crates/const-oid) | 0.10.3 | Apache-2.0 OR MIT |
| [constant_time_eq](https://crates.io/crates/constant_time_eq) | 0.6.2 | CC0-1.0 OR MIT-0 OR Apache-2.0 |
| [cookie](https://crates.io/crates/cookie) | 0.18.4 | MIT OR Apache-2.0 |
| [cordyceps](https://crates.io/crates/cordyceps) | 0.3.5 | MIT |
| [core_detect](https://crates.io/crates/core_detect) | 1.0.0 | MIT/Apache-2.0 |
| [cpubits](https://crates.io/crates/cpubits) | 0.1.1 | MIT OR Apache-2.0 |
| [cpufeatures](https://crates.io/crates/cpufeatures) | 0.3.2 | MIT OR Apache-2.0 |
| [crossbeam-channel](https://crates.io/crates/crossbeam-channel) | 0.5.17 | MIT OR Apache-2.0 |
| [crossbeam-utils](https://crates.io/crates/crossbeam-utils) | 0.8.23 | MIT OR Apache-2.0 |
| [crypto-common](https://crates.io/crates/crypto-common) | 0.2.2 | MIT OR Apache-2.0 |
| [ctor](https://crates.io/crates/ctor) | 1.0.15 | Apache-2.0 OR MIT |
| [ctr](https://crates.io/crates/ctr) | 0.10.1 | MIT OR Apache-2.0 |
| [ctutils](https://crates.io/crates/ctutils) | 0.4.9 | Apache-2.0 OR MIT |
| [curve25519-dalek](https://crates.io/crates/curve25519-dalek) | 5.1.1 | BSD-3-Clause |
| [dashmap](https://crates.io/crates/dashmap) | 6.2.1 | MIT |
| [data-encoding](https://crates.io/crates/data-encoding) | 2.11.1 | MIT |
| [data-encoding-macro](https://crates.io/crates/data-encoding-macro) | 0.1.21 | MIT |
| [der](https://crates.io/crates/der) | 0.8.3 | Apache-2.0 OR MIT |
| [der-parser](https://crates.io/crates/der-parser) | 10.0.0 | MIT OR Apache-2.0 |
| [deranged](https://crates.io/crates/deranged) | 0.5.9 | MIT OR Apache-2.0 |
| [derive_more](https://crates.io/crates/derive_more) | 2.1.1 | MIT |
| [diatomic-waker](https://crates.io/crates/diatomic-waker) | 0.2.3 | MIT OR Apache-2.0 |
| [digest](https://crates.io/crates/digest) | 0.11.3 | MIT OR Apache-2.0 |
| [dirs](https://crates.io/crates/dirs) | 7.0.0 | MIT OR Apache-2.0 |
| [dirs-sys](https://crates.io/crates/dirs-sys) | 0.5.0 | MIT OR Apache-2.0 |
| [dpi](https://crates.io/crates/dpi) | 0.1.2 | Apache-2.0 AND MIT |
| [dunce](https://crates.io/crates/dunce) | 1.0.5 | CC0-1.0 OR MIT-0 OR Apache-2.0 |
| [ed25519](https://crates.io/crates/ed25519) | 3.0.0 | Apache-2.0 OR MIT |
| [ed25519-dalek](https://crates.io/crates/ed25519-dalek) | 3.0.0 | BSD-3-Clause |
| [encoding_rs](https://crates.io/crates/encoding_rs) | 0.8.44 | (Apache-2.0 OR MIT) AND BSD-3-Clause |
| [equivalent](https://crates.io/crates/equivalent) | 1.0.3 | Apache-2.0 OR MIT |
| [erased-serde](https://crates.io/crates/erased-serde) | 0.4.12 | MIT OR Apache-2.0 |
| [etherparse](https://crates.io/crates/etherparse) | 0.21.2 | MIT OR Apache-2.0 |
| [event-listener](https://crates.io/crates/event-listener) | 5.4.2 | Apache-2.0 OR MIT |
| [event-listener-strategy](https://crates.io/crates/event-listener-strategy) | 0.5.4 | Apache-2.0 OR MIT |
| [fastrand](https://crates.io/crates/fastrand) | 2.5.0 | Apache-2.0 OR MIT |
| [fixedbitset](https://crates.io/crates/fixedbitset) | 0.5.9 | MIT OR Apache-2.0 |
| [fnv](https://crates.io/crates/fnv) | 1.0.7 | Apache-2.0 / MIT |
| [foldhash](https://crates.io/crates/foldhash) | 0.2.0 | Zlib |
| [form_urlencoded](https://crates.io/crates/form_urlencoded) | 1.2.3 | MIT OR Apache-2.0 |
| [futures](https://crates.io/crates/futures) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-buffered](https://crates.io/crates/futures-buffered) | 0.2.14 | MIT |
| [futures-channel](https://crates.io/crates/futures-channel) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-core](https://crates.io/crates/futures-core) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-executor](https://crates.io/crates/futures-executor) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-io](https://crates.io/crates/futures-io) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-lite](https://crates.io/crates/futures-lite) | 2.7.0 | Apache-2.0 OR MIT |
| [futures-sink](https://crates.io/crates/futures-sink) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-task](https://crates.io/crates/futures-task) | 0.3.34 | MIT OR Apache-2.0 |
| [futures-util](https://crates.io/crates/futures-util) | 0.3.34 | MIT OR Apache-2.0 |
| [getifaddrs](https://crates.io/crates/getifaddrs) | 0.6.2 | MIT OR Apache-2.0 |
| [getrandom](https://crates.io/crates/getrandom) | 0.2.17 | MIT OR Apache-2.0 |
| [getrandom](https://crates.io/crates/getrandom) | 0.3.4 | MIT OR Apache-2.0 |
| [getrandom](https://crates.io/crates/getrandom) | 0.4.4 | MIT OR Apache-2.0 |
| [ghash](https://crates.io/crates/ghash) | 0.6.0 | Apache-2.0 OR MIT |
| [glob](https://crates.io/crates/glob) | 0.3.4 | MIT OR Apache-2.0 |
| [h2](https://crates.io/crates/h2) | 0.4.21 | MIT |
| [hashbrown](https://crates.io/crates/hashbrown) | 0.14.5 | MIT OR Apache-2.0 |
| [hashbrown](https://crates.io/crates/hashbrown) | 0.17.2 | MIT OR Apache-2.0 |
| [hkdf](https://crates.io/crates/hkdf) | 0.13.0 | MIT OR Apache-2.0 |
| [hmac](https://crates.io/crates/hmac) | 0.13.0 | MIT OR Apache-2.0 |
| [hpke](https://crates.io/crates/hpke) | 0.15.3 | MIT/Apache-2.0 |
| [http](https://crates.io/crates/http) | 1.6.0 | MIT OR Apache-2.0 |
| [http-body](https://crates.io/crates/http-body) | 1.1.0 | MIT |
| [http-body-util](https://crates.io/crates/http-body-util) | 0.1.5 | MIT |
| [httparse](https://crates.io/crates/httparse) | 1.10.1 | MIT OR Apache-2.0 |
| [httpdate](https://crates.io/crates/httpdate) | 1.0.4 | MIT OR Apache-2.0 |
| [hybrid-array](https://crates.io/crates/hybrid-array) | 0.4.16 | MIT OR Apache-2.0 |
| [hyper](https://crates.io/crates/hyper) | 1.13.1 | MIT |
| [hyper-rustls](https://crates.io/crates/hyper-rustls) | 0.27.11 | Apache-2.0 OR ISC OR MIT |
| [hyper-util](https://crates.io/crates/hyper-util) | 0.1.22 | MIT |
| [icu_collections](https://crates.io/crates/icu_collections) | 2.4.0 | Unicode-3.0 |
| [icu_locale_core](https://crates.io/crates/icu_locale_core) | 2.4.0 | Unicode-3.0 |
| [icu_normalizer](https://crates.io/crates/icu_normalizer) | 2.4.0 | Unicode-3.0 |
| [icu_normalizer_data](https://crates.io/crates/icu_normalizer_data) | 2.4.0 | Unicode-3.0 |
| [icu_properties](https://crates.io/crates/icu_properties) | 2.4.0 | Unicode-3.0 |
| [icu_properties_data](https://crates.io/crates/icu_properties_data) | 2.4.0 | Unicode-3.0 |
| [icu_provider](https://crates.io/crates/icu_provider) | 2.4.0 | Unicode-3.0 |
| [identity-hash](https://crates.io/crates/identity-hash) | 0.1.0 | Apache-2.0 OR MIT |
| [idna](https://crates.io/crates/idna) | 1.1.0 | MIT OR Apache-2.0 |
| [idna_adapter](https://crates.io/crates/idna_adapter) | 1.2.2 | Apache-2.0 OR MIT |
| [igd-next](https://crates.io/crates/igd-next) | 0.18.0 | MIT |
| [indexmap](https://crates.io/crates/indexmap) | 2.15.0 | Apache-2.0 OR MIT |
| [infer](https://crates.io/crates/infer) | 0.22.0 | MIT |
| [inout](https://crates.io/crates/inout) | 0.2.6 | MIT OR Apache-2.0 |
| [ipconfig](https://crates.io/crates/ipconfig) | 0.3.5 | MIT OR Apache-2.0 |
| [ipnet](https://crates.io/crates/ipnet) | 2.12.3 | MIT OR Apache-2.0 |
| [iroh](https://crates.io/crates/iroh) | 1.7.0 | MIT OR Apache-2.0 |
| [iroh-base](https://crates.io/crates/iroh-base) | 1.7.0 | MIT OR Apache-2.0 |
| [iroh-dns](https://crates.io/crates/iroh-dns) | 1.7.0 | MIT OR Apache-2.0 |
| [iroh-metrics](https://crates.io/crates/iroh-metrics) | 1.0.3 | MIT OR Apache-2.0 |
| [iroh-relay](https://crates.io/crates/iroh-relay) | 1.7.0 | MIT OR Apache-2.0 |
| [is_terminal_polyfill](https://crates.io/crates/is_terminal_polyfill) | 1.70.2 | MIT OR Apache-2.0 |
| [itoa](https://crates.io/crates/itoa) | 1.0.19 | MIT OR Apache-2.0 |
| [json-patch](https://crates.io/crates/json-patch) | 5.0.0 | MIT/Apache-2.0 |
| [jsonptr](https://crates.io/crates/jsonptr) | 0.8.2 | MIT OR Apache-2.0 |
| [keccak](https://crates.io/crates/keccak) | 0.2.4 | Apache-2.0 OR MIT |
| [kem](https://crates.io/crates/kem) | 0.3.0 | Apache-2.0 OR MIT |
| [keyboard-types](https://crates.io/crates/keyboard-types) | 0.8.3 | MIT OR Apache-2.0 |
| [lazy_static](https://crates.io/crates/lazy_static) | 1.5.1 | MIT OR Apache-2.0 |
| [libc](https://crates.io/crates/libc) | 0.2.192 | MIT OR Apache-2.0 |
| [libloading](https://crates.io/crates/libloading) | 0.9.1 | ISC |
| [litemap](https://crates.io/crates/litemap) | 0.8.3 | Unicode-3.0 |
| [lock_api](https://crates.io/crates/lock_api) | 0.4.14 | MIT OR Apache-2.0 |
| [log](https://crates.io/crates/log) | 0.4.35 | MIT OR Apache-2.0 |
| [lru](https://crates.io/crates/lru) | 0.18.5 | MIT |
| [lru](https://crates.io/crates/lru) | 0.19.3 | MIT |
| [lru-slab](https://crates.io/crates/lru-slab) | 0.1.3 | MIT OR Apache-2.0 OR Zlib |
| [mac-addr](https://crates.io/crates/mac-addr) | 0.3.0 | MIT |
| [matchers](https://crates.io/crates/matchers) | 0.2.0 | MIT |
| [memchr](https://crates.io/crates/memchr) | 2.8.4 | Unlicense OR MIT |
| [mime](https://crates.io/crates/mime) | 0.3.18 | MIT OR Apache-2.0 |
| [minimal-lexical](https://crates.io/crates/minimal-lexical) | 0.2.1 | MIT/Apache-2.0 |
| [minisign-verify](https://crates.io/crates/minisign-verify) | 0.3.2 | MIT |
| [mio](https://crates.io/crates/mio) | 1.2.6 | MIT |
| [ml-kem](https://crates.io/crates/ml-kem) | 0.3.8 | Apache-2.0 OR MIT |
| [module-lattice](https://crates.io/crates/module-lattice) | 0.2.7 | Apache-2.0 OR MIT |
| [muda](https://crates.io/crates/muda) | 0.22.3 | Apache-2.0 OR MIT |
| [n0-dns-resolver](https://crates.io/crates/n0-dns-resolver) | 0.1.2 | MIT OR Apache-2.0 |
| [n0-error](https://crates.io/crates/n0-error) | 1.0.3 | MIT OR Apache-2.0 |
| [n0-future](https://crates.io/crates/n0-future) | 0.3.2 | MIT OR Apache-2.0 |
| [n0-watcher](https://crates.io/crates/n0-watcher) | 1.0.1 | MIT OR Apache-2.0 |
| [netconfig-rs](https://crates.io/crates/netconfig-rs) | 0.1.7 | MIT |
| [netdev](https://crates.io/crates/netdev) | 0.48.1 | MIT |
| [netwatch](https://crates.io/crates/netwatch) | 0.20.3 | MIT OR Apache-2.0 |
| [nom](https://crates.io/crates/nom) | 7.1.3 | MIT |
| [noq](https://crates.io/crates/noq) | 1.7.0 | MIT OR Apache-2.0 |
| [noq-proto](https://crates.io/crates/noq-proto) | 1.7.0 | MIT OR Apache-2.0 |
| [noq-udp](https://crates.io/crates/noq-udp) | 1.7.0 | MIT OR Apache-2.0 |
| [nu-ansi-term](https://crates.io/crates/nu-ansi-term) | 0.50.3 | MIT |
| [num-bigint](https://crates.io/crates/num-bigint) | 0.4.8 | MIT OR Apache-2.0 |
| [num-conv](https://crates.io/crates/num-conv) | 0.2.2 | MIT OR Apache-2.0 |
| [num-integer](https://crates.io/crates/num-integer) | 0.1.47 | MIT OR Apache-2.0 |
| [num-traits](https://crates.io/crates/num-traits) | 0.2.19 | MIT OR Apache-2.0 |
| [num_enum](https://crates.io/crates/num_enum) | 0.7.7 | BSD-3-Clause OR MIT OR Apache-2.0 |
| [oid-registry](https://crates.io/crates/oid-registry) | 0.8.1 | MIT OR Apache-2.0 |
| [once_cell](https://crates.io/crates/once_cell) | 1.21.4 | MIT OR Apache-2.0 |
| [once_cell_polyfill](https://crates.io/crates/once_cell_polyfill) | 1.70.2 | MIT OR Apache-2.0 |
| [open](https://crates.io/crates/open) | 5.4.5 | MIT |
| [option-ext](https://crates.io/crates/option-ext) | 0.2.0 | MPL-2.0 |
| [papaya](https://crates.io/crates/papaya) | 0.2.5 | MIT |
| [parking](https://crates.io/crates/parking) | 2.2.1 | Apache-2.0 OR MIT |
| [parking_lot](https://crates.io/crates/parking_lot) | 0.12.5 | MIT OR Apache-2.0 |
| [parking_lot_core](https://crates.io/crates/parking_lot_core) | 0.9.12 | MIT OR Apache-2.0 |
| [pem](https://crates.io/crates/pem) | 3.0.6 | MIT |
| [pem](https://crates.io/crates/pem) | 4.0.1 | MIT |
| [pem-rfc7468](https://crates.io/crates/pem-rfc7468) | 1.0.0 | Apache-2.0 OR MIT |
| [percent-encoding](https://crates.io/crates/percent-encoding) | 2.3.2 | MIT OR Apache-2.0 |
| [phf](https://crates.io/crates/phf) | 0.14.0 | MIT |
| [phf_shared](https://crates.io/crates/phf_shared) | 0.14.0 | MIT |
| [pin-project](https://crates.io/crates/pin-project) | 1.2.0 | Apache-2.0 OR MIT |
| [pin-project-lite](https://crates.io/crates/pin-project-lite) | 0.2.19 | Apache-2.0 OR MIT |
| [piper](https://crates.io/crates/piper) | 0.2.5 | MIT OR Apache-2.0 |
| [pkcs8](https://crates.io/crates/pkcs8) | 0.11.0 | Apache-2.0 OR MIT |
| [plist](https://crates.io/crates/plist) | 1.11.0 | MIT |
| [polyval](https://crates.io/crates/polyval) | 0.7.3 | Apache-2.0 OR MIT |
| [portable-atomic](https://crates.io/crates/portable-atomic) | 1.15.0 | Apache-2.0 OR MIT |
| [portmapper](https://crates.io/crates/portmapper) | 0.20.3 | MIT OR Apache-2.0 |
| [postcard](https://crates.io/crates/postcard) | 1.2.0 | MIT OR Apache-2.0 |
| [potential_utf](https://crates.io/crates/potential_utf) | 0.1.6 | Unicode-3.0 |
| [powerfmt](https://crates.io/crates/powerfmt) | 0.2.1 | MIT OR Apache-2.0 |
| [quick-xml](https://crates.io/crates/quick-xml) | 0.42.0 | MIT |
| [rand](https://crates.io/crates/rand) | 0.10.5 | MIT OR Apache-2.0 |
| [rand_core](https://crates.io/crates/rand_core) | 0.10.1 | MIT OR Apache-2.0 |
| [rand_pcg](https://crates.io/crates/rand_pcg) | 0.10.3 | MIT OR Apache-2.0 |
| [raw-window-handle](https://crates.io/crates/raw-window-handle) | 0.6.2 | MIT OR Apache-2.0 OR Zlib |
| [rcgen](https://crates.io/crates/rcgen) | 0.14.12 | MIT OR Apache-2.0 |
| [regex](https://crates.io/crates/regex) | 1.13.2 | MIT OR Apache-2.0 |
| [regex-automata](https://crates.io/crates/regex-automata) | 0.4.19 | MIT OR Apache-2.0 |
| [regex-syntax](https://crates.io/crates/regex-syntax) | 0.8.12 | MIT OR Apache-2.0 |
| [reloadable-core](https://crates.io/crates/reloadable-core) | 0.1.0 | MIT |
| [reloadable-state](https://crates.io/crates/reloadable-state) | 0.1.0 | MIT |
| [reqwest](https://crates.io/crates/reqwest) | 0.13.5 | MIT OR Apache-2.0 |
| [ring](https://crates.io/crates/ring) | 0.17.14 | Apache-2.0 AND ISC |
| [rustc-hash](https://crates.io/crates/rustc-hash) | 2.1.5 | Apache-2.0 OR MIT |
| [rusticata-macros](https://crates.io/crates/rusticata-macros) | 4.1.0 | MIT/Apache-2.0 |
| [rustls](https://crates.io/crates/rustls) | 0.23.49 | Apache-2.0 OR ISC OR MIT |
| [rustls-cert-file-reader](https://crates.io/crates/rustls-cert-file-reader) | 0.4.2 | MIT |
| [rustls-cert-read](https://crates.io/crates/rustls-cert-read) | 0.3.0 | MIT |
| [rustls-cert-reloadable-resolver](https://crates.io/crates/rustls-cert-reloadable-resolver) | 0.7.1 | MIT |
| [rustls-pki-types](https://crates.io/crates/rustls-pki-types) | 1.16.0 | MIT OR Apache-2.0 |
| [rustls-platform-verifier](https://crates.io/crates/rustls-platform-verifier) | 0.7.1 | MIT OR Apache-2.0 |
| [rustls-webpki](https://crates.io/crates/rustls-webpki) | 0.103.17 | ISC |
| [ryu](https://crates.io/crates/ryu) | 1.0.23 | Apache-2.0 OR BSL-1.0 |
| [same-file](https://crates.io/crates/same-file) | 1.0.6 | Unlicense/MIT |
| [scopeguard](https://crates.io/crates/scopeguard) | 1.2.0 | MIT OR Apache-2.0 |
| [seize](https://crates.io/crates/seize) | 0.5.1 | MIT |
| [semver](https://crates.io/crates/semver) | 1.0.28 | MIT OR Apache-2.0 |
| [serde](https://crates.io/crates/serde) | 1.0.230 | MIT OR Apache-2.0 |
| [serde-untagged](https://crates.io/crates/serde-untagged) | 0.1.9 | MIT OR Apache-2.0 |
| [serde_bytes](https://crates.io/crates/serde_bytes) | 0.11.19 | MIT OR Apache-2.0 |
| [serde_core](https://crates.io/crates/serde_core) | 1.0.230 | MIT OR Apache-2.0 |
| [serde_json](https://crates.io/crates/serde_json) | 1.0.157 | MIT OR Apache-2.0 |
| [serde_spanned](https://crates.io/crates/serde_spanned) | 1.1.3 | MIT OR Apache-2.0 |
| [serde_with](https://crates.io/crates/serde_with) | 3.25.0 | MIT OR Apache-2.0 |
| [serdect](https://crates.io/crates/serdect) | 0.4.3 | Apache-2.0 OR MIT |
| [serialize-to-javascript](https://crates.io/crates/serialize-to-javascript) | 0.1.2 | MIT OR Apache-2.0 |
| [sha1](https://crates.io/crates/sha1) | 0.11.0 | MIT OR Apache-2.0 |
| [sha1_smol](https://crates.io/crates/sha1_smol) | 1.0.1 | BSD-3-Clause |
| [sha2](https://crates.io/crates/sha2) | 0.11.3 | MIT OR Apache-2.0 |
| [sha3](https://crates.io/crates/sha3) | 0.12.0 | MIT OR Apache-2.0 |
| [shake](https://crates.io/crates/shake) | 0.1.0 | MIT OR Apache-2.0 |
| [sharded-slab](https://crates.io/crates/sharded-slab) | 0.1.7 | MIT |
| [signature](https://crates.io/crates/signature) | 3.0.0 | Apache-2.0 OR MIT |
| [simdutf8](https://crates.io/crates/simdutf8) | 0.1.5 | MIT OR Apache-2.0 |
| [simple-dns](https://crates.io/crates/simple-dns) | 0.13.1 | MIT |
| [siphasher](https://crates.io/crates/siphasher) | 1.0.6 | MIT OR Apache-2.0 |
| [slab](https://crates.io/crates/slab) | 0.4.12 | MIT |
| [slotmap](https://crates.io/crates/slotmap) | 1.1.1 | Zlib |
| [smallvec](https://crates.io/crates/smallvec) | 1.16.7 | MIT OR Apache-2.0 |
| [socket2](https://crates.io/crates/socket2) | 0.6.7 | MIT OR Apache-2.0 |
| [spin](https://crates.io/crates/spin) | 0.10.1 | MIT |
| [spki](https://crates.io/crates/spki) | 0.8.1 | Apache-2.0 OR MIT |
| [sponge-cursor](https://crates.io/crates/sponge-cursor) | 0.1.0 | MIT OR Apache-2.0 |
| [stable_deref_trait](https://crates.io/crates/stable_deref_trait) | 1.2.1 | MIT OR Apache-2.0 |
| [strsim](https://crates.io/crates/strsim) | 0.11.1 | MIT |
| [strum](https://crates.io/crates/strum) | 0.28.0 | MIT |
| [subtle](https://crates.io/crates/subtle) | 2.6.1 | BSD-3-Clause |
| [sync_wrapper](https://crates.io/crates/sync_wrapper) | 1.0.3 | Apache-2.0 |
| [tao](https://crates.io/crates/tao) | 0.38.0 | Apache-2.0 |
| [tauri](https://crates.io/crates/tauri) | 2.13.1 | Apache-2.0 OR MIT |
| [tauri-plugin-single-instance](https://crates.io/crates/tauri-plugin-single-instance) | 2.5.5 | Apache-2.0 OR MIT |
| [tauri-runtime](https://crates.io/crates/tauri-runtime) | 2.13.1 | Apache-2.0 OR MIT |
| [tauri-runtime-wry](https://crates.io/crates/tauri-runtime-wry) | 2.14.0 | Apache-2.0 OR MIT |
| [tauri-utils](https://crates.io/crates/tauri-utils) | 2.11.1 | Apache-2.0 OR MIT |
| [tempfile](https://crates.io/crates/tempfile) | 3.27.0 | MIT OR Apache-2.0 |
| [thiserror](https://crates.io/crates/thiserror) | 2.0.27 | MIT OR Apache-2.0 |
| [thread_local](https://crates.io/crates/thread_local) | 1.1.10 | MIT OR Apache-2.0 |
| [time](https://crates.io/crates/time) | 0.3.55 | MIT OR Apache-2.0 |
| [time-core](https://crates.io/crates/time-core) | 0.1.9 | MIT OR Apache-2.0 |
| [tinystr](https://crates.io/crates/tinystr) | 0.8.5 | Unicode-3.0 |
| [tinyvec](https://crates.io/crates/tinyvec) | 1.13.3 | Zlib OR Apache-2.0 OR MIT |
| [tokio](https://crates.io/crates/tokio) | 1.55.1 | MIT |
| [tokio-rustls](https://crates.io/crates/tokio-rustls) | 0.26.6 | MIT OR Apache-2.0 |
| [tokio-rustls-acme](https://crates.io/crates/tokio-rustls-acme) | 0.11.0 | Apache-2.0 OR MIT |
| [tokio-stream](https://crates.io/crates/tokio-stream) | 0.1.19 | MIT |
| [tokio-util](https://crates.io/crates/tokio-util) | 0.7.20 | MIT |
| [tokio-websockets](https://crates.io/crates/tokio-websockets) | 0.13.4 | MIT |
| [toml](https://crates.io/crates/toml) | 1.2.3+spec-1.1.0 | MIT OR Apache-2.0 |
| [toml_datetime](https://crates.io/crates/toml_datetime) | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 |
| [toml_parser](https://crates.io/crates/toml_parser) | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 |
| [toml_writer](https://crates.io/crates/toml_writer) | 1.2.0+spec-1.1.0 | MIT OR Apache-2.0 |
| [tower](https://crates.io/crates/tower) | 0.5.3 | MIT |
| [tower-http](https://crates.io/crates/tower-http) | 0.6.11 | MIT |
| [tower-layer](https://crates.io/crates/tower-layer) | 0.3.3 | MIT |
| [tower-service](https://crates.io/crates/tower-service) | 0.3.3 | MIT |
| [tracing](https://crates.io/crates/tracing) | 0.1.45 | MIT |
| [tracing-core](https://crates.io/crates/tracing-core) | 0.1.37 | MIT |
| [tracing-log](https://crates.io/crates/tracing-log) | 0.2.0 | MIT |
| [tracing-subscriber](https://crates.io/crates/tracing-subscriber) | 0.3.24 | MIT |
| [tray-icon](https://crates.io/crates/tray-icon) | 0.27.0 | MIT OR Apache-2.0 |
| [try-lock](https://crates.io/crates/try-lock) | 0.2.5 | MIT |
| [tun-rs](https://crates.io/crates/tun-rs) | 2.8.21 | Apache-2.0 |
| [typeid](https://crates.io/crates/typeid) | 1.0.3 | MIT OR Apache-2.0 |
| [typenum](https://crates.io/crates/typenum) | 1.20.1 | MIT OR Apache-2.0 |
| [unicode-normalization](https://crates.io/crates/unicode-normalization) | 0.1.26 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| [unicode-script](https://crates.io/crates/unicode-script) | 0.5.9 | MIT OR Apache-2.0 |
| [unicode-security](https://crates.io/crates/unicode-security) | 0.1.4 | MIT/Apache-2.0 |
| [unicode-segmentation](https://crates.io/crates/unicode-segmentation) | 1.14.0 | MIT OR Apache-2.0 |
| [universal-hash](https://crates.io/crates/universal-hash) | 0.6.1 | MIT OR Apache-2.0 |
| [untrusted](https://crates.io/crates/untrusted) | 0.9.0 | ISC |
| [url](https://crates.io/crates/url) | 2.5.9 | MIT OR Apache-2.0 |
| [urlpattern](https://crates.io/crates/urlpattern) | 0.6.0 | MIT |
| [utf8_iter](https://crates.io/crates/utf8_iter) | 1.1.0 | Apache-2.0 OR MIT |
| [utf8parse](https://crates.io/crates/utf8parse) | 0.2.2 | Apache-2.0 OR MIT |
| [utf_types](https://crates.io/crates/utf_types) | 1.0.0 | Apache-2.0 OR MIT |
| [uuid](https://crates.io/crates/uuid) | 1.30.0 | Apache-2.0 OR MIT |
| [walkdir](https://crates.io/crates/walkdir) | 2.5.1 | Unlicense/MIT |
| [want](https://crates.io/crates/want) | 0.3.2 | MIT |
| [web-time](https://crates.io/crates/web-time) | 1.1.0 | MIT OR Apache-2.0 |
| [webpki-roots](https://crates.io/crates/webpki-roots) | 1.0.12 | CDLA-Permissive-2.0 |
| [webview2-com](https://crates.io/crates/webview2-com) | 0.39.1 | MIT |
| [webview2-com-sys](https://crates.io/crates/webview2-com-sys) | 0.39.1 | MIT |
| [widestring](https://crates.io/crates/widestring) | 1.2.1 | MIT OR Apache-2.0 |
| [winapi-util](https://crates.io/crates/winapi-util) | 0.1.11 | Unlicense OR MIT |
| [window-vibrancy](https://crates.io/crates/window-vibrancy) | 0.8.1 | Apache-2.0 OR MIT |
| [windows](https://crates.io/crates/windows) | 0.61.3 | MIT OR Apache-2.0 |
| [windows](https://crates.io/crates/windows) | 0.62.2 | MIT OR Apache-2.0 |
| [windows-collections](https://crates.io/crates/windows-collections) | 0.2.0 | MIT OR Apache-2.0 |
| [windows-collections](https://crates.io/crates/windows-collections) | 0.3.2 | MIT OR Apache-2.0 |
| [windows-core](https://crates.io/crates/windows-core) | 0.61.2 | MIT OR Apache-2.0 |
| [windows-core](https://crates.io/crates/windows-core) | 0.62.2 | MIT OR Apache-2.0 |
| [windows-future](https://crates.io/crates/windows-future) | 0.2.1 | MIT OR Apache-2.0 |
| [windows-future](https://crates.io/crates/windows-future) | 0.3.2 | MIT OR Apache-2.0 |
| [windows-link](https://crates.io/crates/windows-link) | 0.1.3 | MIT OR Apache-2.0 |
| [windows-link](https://crates.io/crates/windows-link) | 0.101.0 | MIT OR Apache-2.0 |
| [windows-link](https://crates.io/crates/windows-link) | 0.2.1 | MIT OR Apache-2.0 |
| [windows-numerics](https://crates.io/crates/windows-numerics) | 0.2.0 | MIT OR Apache-2.0 |
| [windows-numerics](https://crates.io/crates/windows-numerics) | 0.3.1 | MIT OR Apache-2.0 |
| [windows-registry](https://crates.io/crates/windows-registry) | 0.101.0 | MIT OR Apache-2.0 |
| [windows-result](https://crates.io/crates/windows-result) | 0.101.0 | MIT OR Apache-2.0 |
| [windows-result](https://crates.io/crates/windows-result) | 0.3.4 | MIT OR Apache-2.0 |
| [windows-result](https://crates.io/crates/windows-result) | 0.4.1 | MIT OR Apache-2.0 |
| [windows-strings](https://crates.io/crates/windows-strings) | 0.101.0 | MIT OR Apache-2.0 |
| [windows-strings](https://crates.io/crates/windows-strings) | 0.4.2 | MIT OR Apache-2.0 |
| [windows-strings](https://crates.io/crates/windows-strings) | 0.5.1 | MIT OR Apache-2.0 |
| [windows-sys](https://crates.io/crates/windows-sys) | 0.101.0 | MIT OR Apache-2.0 |
| [windows-sys](https://crates.io/crates/windows-sys) | 0.61.2 | MIT OR Apache-2.0 |
| [windows-threading](https://crates.io/crates/windows-threading) | 0.1.0 | MIT OR Apache-2.0 |
| [windows-threading](https://crates.io/crates/windows-threading) | 0.2.1 | MIT OR Apache-2.0 |
| [windows-version](https://crates.io/crates/windows-version) | 0.1.7 | MIT OR Apache-2.0 |
| [winnow](https://crates.io/crates/winnow) | 1.0.5 | MIT |
| [winreg](https://crates.io/crates/winreg) | 0.56.0 | MIT |
| [wmi](https://crates.io/crates/wmi) | 0.18.4 | MIT OR Apache-2.0 |
| [writeable](https://crates.io/crates/writeable) | 0.6.4 | Unicode-3.0 |
| [wry](https://crates.io/crates/wry) | 0.58.2 | Apache-2.0 OR MIT |
| [x25519-dalek](https://crates.io/crates/x25519-dalek) | 3.0.0 | BSD-3-Clause |
| [x509-parser](https://crates.io/crates/x509-parser) | 0.18.1 | MIT OR Apache-2.0 |
| [xml-rs](https://crates.io/crates/xml-rs) | 0.8.29 | MIT |
| [xmltree](https://crates.io/crates/xmltree) | 0.10.3 | MIT |
| [yasna](https://crates.io/crates/yasna) | 0.6.0 | MIT OR Apache-2.0 |
| [yoke](https://crates.io/crates/yoke) | 0.8.4 | Unicode-3.0 |
| [zerofrom](https://crates.io/crates/zerofrom) | 0.1.8 | Unicode-3.0 |
| [zeroize](https://crates.io/crates/zeroize) | 1.9.2 | Apache-2.0 OR MIT |
| [zerotrie](https://crates.io/crates/zerotrie) | 0.2.5 | Unicode-3.0 |
| [zerovec](https://crates.io/crates/zerovec) | 0.11.9 | Unicode-3.0 |
| [zmij](https://crates.io/crates/zmij) | 1.0.23 | MIT |
