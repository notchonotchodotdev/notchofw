# 0010. Plugin network access on `reqwest` with a filtering resolver

- **Status:** Accepted
- **Date:** 2026-12-23
- **Ticket:** NOT-86 (T-902)

## Context

Plugins `fetch` from hosts their manifest lists (spec §13.3). A listed name can still resolve to a loopback, private or cloud-metadata address, at first or after a rebinding, so the check has to happen on the addresses actually connected to, not on the name. The core must not import HTTP code (spec §5.3) and its tests must not touch the network (spec §3.1).

## Decision

We will split the network service in two. `notcho_core::network` holds the `Resolver` and `HttpClient` ports, the address filter (`is_public`, `FilteringResolver`) and, from T-903 on, the fetch policy, all tested with in-memory fakes. A new crate, `notcho-network`, holds the adapters: `ReqwestClient` and `SystemResolver`.

`ReqwestClient` is `reqwest` 0.13, pinned, with default features off and only `rustls-no-provider` and `gzip`. It asks for gzip and counts body bytes as they arrive, decompressed, so a body over 10 MB, a gzip bomb included, is cut off while it streams. TLS is rustls on the `ring` provider (pinned, default features off, `std` and `tls12` only), with certificates checked by `rustls-platform-verifier` against the operating system's trust store. It runs HTTP/1.1 on its own one-worker Tokio runtime. Every lookup goes through the `Resolver` it was built with; production passes `FilteringResolver` over `SystemResolver`. `reqwest` connects only to the addresses that resolver returns, so the filter can't be bypassed by a second lookup. The adapter follows no redirect (the core re-checks each hop against the allowlist), ignores proxy settings (a proxy would resolve names itself), never retries, sends no `Referer` and keeps no cookie jar. The User-Agent is fixed to `notcho/<version>` and the connect timeout is 10 s. The resolver's refusal reaches the core as `HttpError::Blocked`, found in the error's chain of causes.

A host with one public and one private address is refused outright, since either could be the one connected to. Addresses written as IPv6 but standing for IPv4 (mapped, compatible, NAT64) are judged as the IPv4 address.

## Alternatives considered

- **`reqwest`'s `rustls` feature (aws-lc-rs).** The default provider, but it builds C and assembly with CMake, which complicates Windows and Linux CI; `ring` is smaller and needs only a C compiler.
- **`webpki-roots` instead of the platform verifier.** Bundles Mozilla's roots, but ignores the user's and their organisation's trust settings and needs a release to update.
- **`hickory-dns`.** A pure-Rust resolver, but a large dependency, and it doesn't honour the system's resolver configuration as `getaddrinfo` does; filtering works the same on either.
- **Checking addresses after connecting** (a connector layer reading the peer address). Works, but couples the filter to `hyper`'s connector types; a resolver is the narrower port and is what spec §3.2 names.
- **More encodings (Brotli, zstd, deflate).** Each adds a decompressor reachable by any server a plugin may call; gzip covers the web.
- **HTTP/2.** Adds `h2` for little gain on small plugin requests; it can be turned on later without changing the ports.

## Consequences

- The core stays free of HTTP and its policy is tested deterministically; only the adapter's own contract test opens a socket, to a loopback server that only that test's resolver can reach.
- `THIRD_PARTY_NOTICES` lists `reqwest`, `hyper`, `rustls`, `ring`, `rustls-platform-verifier`, `tokio` and their dependencies.
- Spec §13.3 describes the mechanism. T-903 adds the policy (allowlist, redirects, limits, concurrency) on these ports.

## Amendment (T-903a, NOT-231): `fetch` over the bridge

- The bridge carries a fetch as the `fetch` host call (`FetchArgs`, `FetchReply` in `notcho-protocol::bridge`), bodies as base64 since the bridge is JSON. Aborting is a second call, `fetch.abort`, naming the first; the core stops the exchange and the sandbox rejects the promise itself, so an abort never waits on the network.
- Header values cross every layer as byte strings (one character per byte, as the web's `Headers` keeps them). The adapter used to read a response's header bytes as lossy UTF-8, which turned a non-UTF-8 value into U+FFFD, a character `Headers` refuses; it now maps each byte to one character, and sends each character as one byte.
- The errors stay as above: a timeout, a body over 10 MB, too many redirects and a failed connection reject with `TypeError`; a host or address the rules refuse with `NetworkBlockedError`.

## Amendment (T-1807d, NOT-286): aws-lc-rs for post-quantum key exchange

rustls 0.23.48 deprecated its `ring` provider: `ring` has no post-quantum key exchange, and rustls's next releases build on one that does. `notcho-network` builds with `-D warnings`, so it stayed pinned at 0.23.47, which would block the fix for the next rustls advisory. TLS now runs on rustls's `aws-lc-rs` provider (rustls 0.23.49, features `aws_lc_rs`, `prefer-post-quantum`, `std`, `tls12`), which offers X25519MLKEM768 first, so traffic recorded today can't be read later by a quantum computer, and falls back to X25519 and the NIST curves for servers without it. The CMake objection above no longer holds: `aws-lc-sys` builds with the C compiler alone, and on Windows x64 `aws-lc-rs`'s `prebuilt-nasm` feature uses prebuilt objects for its assembly, so neither developers nor CI install NASM. Rejected: building a provider from `ring`'s parts by hand, which silences the deprecation but leaves key exchange classical; rustls adds no post-quantum group for `ring`. `THIRD_PARTY_NOTICES` now lists `aws-lc-rs` and `aws-lc-sys`; `ring` isn't built for our targets any more (`cargo tree` lists it nowhere), though `Cargo.lock`, which resolves every target, and so the notices still carry it.
