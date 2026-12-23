# 0008. Package archives read with the `zip` crate

- **Status:** Accepted
- **Date:** 2026-12-23
- **Ticket:** NOT-77 (T-801)

## Context

A `.notchoplugin` is a zip that comes from anyone (spec §12.1). The core must read it without panicking, without inflating more than 50 MB, and without trusting any size, name or flag in it. It needs stored and deflated entries only. Writing zips is the SDK's job (`notcho pack`, T-715), not the core's.

## Decision

We will read packages with `zip` (zip-rs/zip2), pinned to an exact version, with default features off and only `deflate-flate2`. `flate2` is pinned too and built on its pure-Rust `miniz_oxide` backend, so the inflater is pure Rust with no C (`miniz_oxide` forbids `unsafe` code). Unicode NFC for duplicate names comes from `unicode-normalization`, also pinned.

The `zip` crate stays behind the `PackageArchive` port (`notcho_core::package`). It only lists entries (raw, without decrypting or inflating) and reads one entry up to a byte limit. Every §12.1 rule is checked in `read_package` against the listing first, and each entry is then read to at most its declared size plus one byte, so a size that lies is caught without reading more. A package over 20 MB is refused before its directory is parsed.

## Alternatives considered

- **Our own zip directory parser on `miniz_oxide`.** Smallest dependency tree, but we would own a parser of hostile input that `zip` already fuzzes and maintains.
- **`zip` with default features.** Pulls in AES, bzip2, LZMA, zstd and PPMd, which packages never need and which widen what an attacker can reach. Entries using them read as malformed.
- **`rc-zip` or `rawzip`.** Smaller and sans-I/O, but less used, and they still need an inflater wired in by hand.
- **`flate2` on `zlib-rs`.** Faster, but larger and with `unsafe`; package size makes speed irrelevant.

## Consequences

- Only stored and deflated entries are readable; a package using any other method is refused as malformed.
- The zip directory of a package up to 20 MB is held in memory while it is read.
- `THIRD_PARTY_NOTICES` lists `zip`, `flate2`, `miniz_oxide`, `unicode-normalization` and their dependencies.
- Spec §12.1 names the readable compression methods; fuzzing the reader (spec §17) runs against `read_package` on `ZipArchive`.
