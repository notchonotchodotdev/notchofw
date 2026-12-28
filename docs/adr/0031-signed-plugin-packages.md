# 0031. Signed plugin packages

- **Status:** Accepted
- **Date:** 2026-12-25
- **Ticket:** NOT-471 (T-2401); built by NOT-472 (T-2402), NOT-473 (T-2403) and NOT-474 (T-2404)

## Context

A `.notchoplugin` (spec §12.1) says nothing about who made it. Installing one shows the manifest's `author`, which anyone can type, and an update of the same `id` replaces the installed code after a warning (§12.3). Shared plugins, update feeds, a marketplace (M25) and standalone apps that hand their plugin to notcho (the standalone-apps ADR) all need two answers the package can't give today: did this file change since its developer made it, and is this update from the developer of the plugin I already have?

The package format freezes at 1.0 (§21), and signing lands after it (M24). So 1.0 must already accept a signed package, or every 1.0 host would refuse every signed package the day signing ships.

Current practice:

- **minisign and signify** sign files with bare Ed25519 keys and no certificates. minisign signs a hash of the file, and a second signature over the signature and a trusted comment ([minisign](https://jedisct1.github.io/minisign/), [format](https://docs.rs/minisign-verify/latest/src/minisign_verify/lib.rs.html)). OpenBSD's signify makes each release's key ahead of time and ships it in the release before, a trust path from one key to the next. signify has no revocation ([signify](https://flak.tedunangst.com/post/signify), [critique](https://isopenbsdsecu.re/mitigations/signify/)).
- **Android's APK Signature Scheme v3** pins the app's signing key on first install. An update must use the same key or carry a proof-of-rotation: a list from oldest to newest key, each signed by the one before ([APK v3](https://source.android.com/docs/security/features/apksigning/v3)).
- **Chrome's CRX3** signs `"CRX3 SignedData\x00"` + a header + the archive, with a developer key and a separate Web Store "publisher" proof. Chrome can require the store's proof ([crx3.proto](https://chromium.googlesource.com/chromium/src/+/HEAD/components/crx_file/crx3.proto)). The VS Code Marketplace signs every extension on publish and VS Code checks it on install ([Microsoft](https://developer.microsoft.com/blog/security-and-trust-in-visual-studio-marketplace/)).
- **Sigstore and npm provenance** sign in CI without long-lived keys: a short-lived certificate tied to the CI's identity, recorded in a public transparency log (Rekor) ([npm provenance](https://docs.npmjs.com/generating-provenance-statements), [Sigstore](https://docs.sigstore.dev/)). That needs online services to sign and an OIDC identity, and verifying it offline needs a trust root and the log's inclusion proof.
- **Apple notarization** is a store-side scan that issues a ticket for the code's hashes. The ticket can be stapled to the app for offline checks, and it doesn't change the developer's signature ([notarization](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution), [stapling](https://developer.apple.com/forums/thread/720093)).

## Decision

### Keys

We will sign with **Ed25519** (RFC 8032, pure, not prehashed), one key pair per developer, not per plugin. A public key is written `ed25519:<base64url of its 32 bytes, unpadded>`. Prompts and Settings show its **fingerprint**: the first 8 bytes of the key's SHA-256, in hex, as four groups (`3f2a 91c0 7be4 05d1`).

The private key lives in the **OS keychain**: the macOS Keychain, the Windows Credential Manager, or the Secret Service on Linux. It is never written to disk in the clear. `notcho keys new|show|export` manages it (NOT-472), `rotate` (NOT-518) and `revoke` (NOT-522). `export` writes a passphrase-encrypted file, for a backup and for CI, which gives it to `notcho pack` in an environment variable.

### The signature file

The signature is one file at the package root, **`notcho.sig`**, UTF-8 JSON of at most 64 KB:

```json
{
  "v": 1,
  "statement": {
    "plugin": "com.example.focus",
    "version": "1.2.0",
    "developer": "ed25519:2b4x…",
    "files": {
      "assets/icon.png": "sha256:9f86d0…",
      "index.js": "sha256:e3b0c4…",
      "notcho.json": "sha256:5e8848…"
    }
  },
  "signature": "<base64url>",
  "rotations": [{ "from": "ed25519:…", "to": "ed25519:2b4x…", "signature": "<base64url>" }],
  "countersignature": { "key": "ed25519:…", "signature": "<base64url>" }
}
```

- **What it covers.** `files` lists every file entry of the archive except `notcho.sig` itself, by its path as stored, each with the SHA-256 of its bytes. Directory entries aren't listed. The manifest is one of those files, so its every byte is covered. `plugin` and `version` repeat the manifest's `id` and `version`, so a verifier knows what was signed without trusting the manifest.
- **Canonical form.** What is signed is the statement in the JSON Canonicalization Scheme ([RFC 8785](https://www.rfc-editor.org/rfc/rfc8785)): keys sorted, no whitespace, so the archive's order and the JSON's spacing don't matter. Each kind of signature signs a different prefix, followed by the canonical JSON:
  - the developer's signature signs `notcho-package-v1\n` and the statement;
  - a marketplace countersignature signs `notcho-marketplace-v1\n` and the statement;
  - a rotation signs `notcho-rotate-v1\n` and `{"from","to"}`;
  - a revocation signs `notcho-revoke-v1\n` and `{"revoked"}`.

  A signature made for one purpose can't be replayed as another, as CRX3's `"CRX3 SignedData\x00"` prefix does it.
- **Why hash the files, not the zip.** The archive's bytes depend on the zip writer. Per-file hashes let a marketplace re-zip a package, and let the core check the files it already reads one by one under the §12.1 limits, without a second pass over the archive.

### Verification

The core verifies a package after the §12.1 archive checks, and before the manifest is validated or anything is copied (NOT-473). A package that fails any check is refused, with a message saying which check failed:

1. `notcho.sig` parses and its `v` is 1. Another `v` is refused as needing a newer notcho.
2. `files` names exactly the archive's files other than `notcho.sig`: none missing, none extra. Each hash matches.
3. `plugin` and `version` equal the manifest's.
4. `signature` verifies with `developer`'s key.
5. `rotations`, if present, form a chain: each link verifies with its `from` key, and the last link's `to` is `developer`.
6. A `countersignature` by a marketplace key the host ships with must verify, and then the prompt names the marketplace as having checked the package. A countersignature by a key the host doesn't know is ignored and logged, since it may be a newer marketplace key.

### Trust: first install, then the same key

- **First install.** A signed package's developer key is **pinned** in the plugin's registry entry (§13.2), trust on first use. The install prompt shows the developer's fingerprint and "Verified", or the marketplace's name when it countersigned.
- **Update.** The new package must be signed by the pinned key, or by a key that `rotations` reaches from it. The pin then moves to the new key. These updates are refused, and nothing changes:
  - an unsigned update of a pinned plugin;
  - an update signed by another key with no rotation chain.

  The refusal says the plugin can only be replaced by uninstalling it first. That loses its storage, a cost the user chooses knowingly.
- **An unsigned plugin updated by a signed package** is allowed: the update pins the key, and the prompt says the plugin is now signed. This is how a 1.0 plugin moves to signing.
- **Downgrades** still need the explicit confirmation of §12.3. The signed `version` stops a downgrade from passing as an upgrade, but it doesn't stop a rollback to an older signed version, which is why the confirmation stays.

### Rotation and revocation

- **Rotation.** `notcho keys rotate` makes a new key and has the old one sign `{from, to}`, as APK v3's proof-of-rotation. Each later package carries the chain, so a host pinned to any earlier key in it accepts the package. A host whose pinned key isn't in the chain refuses the update, as for any other key change.
- **Revocation.** A revocation names a key and is signed by that key itself, or by a marketplace key. A thief can't undo a revocation made with the stolen key, so a developer whose key leaked can still revoke it. Revocations reach hosts through update feeds and the marketplace's list (NOT-474) and are kept in the registry. After that:
  - nothing signed by the revoked key installs or updates;
  - a rotation the revoked key signed is no longer accepted;
  - the plugins it signed stay installed, and Settings flags them and offers to uninstall;
  - a marketplace revocation, for malware, also disables them.
- **A lost key** without a rotation can't be recovered: the plugin's users must uninstall and reinstall. That is the price of having no central authority. `notcho keys export` exists so a developer keeps a backup.

### Unsigned packages: allowed, with a warning

An unsigned package installs, and its prompt says plainly that notcho can't tell who made it or whether it changed. We don't limit unsigned packages to developer mode, for three reasons:

- Every 1.0 package is unsigned, and signing ships after 1.0. A rule against unsigned packages would break all of them.
- A first install of a signed package proves only continuity (same key as next time), not who the developer is. So refusing unsigned first installs would add friction for little protection.
- The path most users take, the marketplace, requires signed packages (M25).

Unsigned packages stay a visible, second-class path: they get no pin, no "Verified", and can't update a pinned plugin. We can tighten this rule later without changing the format.

### Standalone apps

A standalone app's handoff (the standalone-apps ADR) gives notcho the plugin's `.notchoplugin` unchanged. notcho verifies it exactly as any install, and the pin ties the app's later handoffs to the same developer key. The app's own code signature (Developer ID, Authenticode) doesn't vouch for the plugin inside it. Since no user chose the file, the handoff should accept only signed packages. That ADR decides the rule.

### What 1.0 does now

§12.1 reserves `notcho.sig`. A 1.0 host accepts a package holding it, ignores its contents and installs the package as unsigned. A 1.0 reader therefore takes a signed package, and signing changes no rule a 1.0 package or reader depends on.

## Amendment: update feeds (NOT-474, T-2404)

ADR 0031 said feeds carry new versions and revocations without saying what a feed is. This is the format, the check and the limits.

### The feed

A plugin opts in with the manifest's `updates`: the `https://` URL of its feed (spec §12.2; optional, additive, schema v1). The feed is UTF-8 JSON of at most 256 KB:

```json
{
  "v": 1,
  "feed": {
    "plugin": "com.example.focus",
    "developer": "ed25519:2b4x…",
    "expires": 1769904000,
    "versions": [
      {
        "version": "1.3.0",
        "notcho": "^1.0.0",
        "url": "https://example.com/focus-1.3.0.notchoplugin",
        "sha256": "sha256:9f86d0…",
        "size": 48213
      }
    ]
  },
  "signature": "<base64url>",
  "rotations": [{ "from": "ed25519:…", "to": "ed25519:2b4x…", "signature": "<base64url>" }],
  "revocations": [{ "revoked": "ed25519:…", "signature": "<base64url>" }]
}
```

- **Signed like a package.** `signature` is `developer`'s over `notcho-feed-v1\n` and the `feed` object in RFC 8785 canonical JSON: a fifth prefix, so a feed signature can't be replayed as any other. `notcho feed` writes it from built packages with the developer's key (§18).
- **Trusted like a package.** The feed must name the installed plugin, and its key must pass §13.6's rules against the plugin's pin, as an update's package would: the pinned key or one `rotations` reaches from it, and no revoked key on the way. A plugin installed unsigned takes the feed's key as a signed update would, so its feed can move it to signing. A feed is never trusted for a plugin it doesn't name.
- **Expiry.** `expires`, inside the signed object, is when the feed stops being trusted, in seconds since 1970 (UTC). Once the host's clock reaches it, the feed is refused and the log says it expired. Without it, anyone who can block the feed, or serve an old copy of it, could hold a plugin at an old version forever, unnoticed: TUF's freeze attack ([TUF](https://theupdateframework.io/docs/security/)). `notcho feed` sets it 30 days ahead, or 1 to 365 days with `NOTCHO_FEED_DAYS`, so a developer re-signs the feed on a schedule even when nothing changed. A feed without `expires` is refused whole, like any field that doesn't read. A host whose clock runs wrong refuses fresh feeds or takes stale ones; it still installs nothing without the package's own checks and the prompt.
- **Each version** gives its `version`, the manifest's `engines.notcho` range as `notcho`, the package's `url` (`https://` with a host name, so a feed listing an address is refused whole), its `sha256` (`sha256:` and 64 lowercase hex digits) and `size` in bytes (1 to 20 MB, §12.1's limit). The host picks the newest version above the installed one whose `notcho` range takes the host's version; a pre-release only when the installed version is one. A feed whose `v` isn't 1, or any field of which doesn't read, is refused whole.
- **The download** must be exactly `size` bytes with that `sha256`, and a package of the same `id` and `version`. It then goes through the install path unchanged (§12.3): its own `notcho.sig` is verified and the trust rules applied again, and the user sees the update prompt with the permission changes. Nothing installs without that prompt; `keepPageOnUpdate` applies as to any update.
- **Revocations** sit beside `feed`, outside its signature, since each carries its own: the revoked key's or a known marketplace's. So a feed signed by a key that has since leaked, or a mirror, can still deliver one, and nobody can forge one. Each is passed to the registry (`Manager::revoke`), which keeps it only if it verifies, before the feed's own signature is checked, so a feed signed by a key it revokes is refused.

### Checking

The core checks every installed plugin that has `updates` a minute after launch, then every 24 hours, and when the host asks (Check for Updates). A check of a plugin whose last one is still running, or whose install prompt is up, is skipped. A standalone app's own plugin is never checked: it updates with its app (ADR 0030, Sparkle), since the handoff hands the host the package the app bundles and would undo a feed update. A core that becomes a guest checks nothing and drops the answers of checks already in flight, so no prompt is queued where nothing draws. Requests go through the network port without the plugin's allowlist, the way a plugin's `fetch` reaches public addresses only (§13.3): `GET`, no cookies or credentials, up to 5 redirects. Every URL, the feed's, a package's and each redirect's, must be `https://` with a host name: an address written in the URL would bypass the resolver that keeps the port off private addresses. Bodies are capped at the request's own limit: 256 KB for a feed and the version's `size` for a package, which is what lets a package exceed the 10 MB a plugin's `fetch` may read. A failure is logged for the plugin and the next check tries again.

### Marketplaces

A marketplace (M25) lists each plugin with the developer's own feed, served as it is, since only the developer's key can sign it. The marketplace's countersignature stays in each package's `notcho.sig`. Its revocations, signed by its key, go into the `revocations` of the feeds it serves and into its own list, which uses the same `{ revoked, signature }` entries.

### Limits

- The feed proves which package the developer released, not that the user wants it: the prompt still asks.
- A feed that stops being served leaves the plugin at its version. An attacker who can block the feed or replay an old copy holds a plugin back only until the copy expires (30 days by default); after that the log says the feed expired. Nothing tells the user in the app yet.
- Rotations and revocations are delivered. `notcho keys rotate` (NOT-518) makes a rotation and keeps the chain with the key in the keychain and in exported backups, so every later package and feed carries it. `notcho keys revoke` (NOT-522) makes the keychain's key's own revocation and adds it to the feeds named.

### Expiry and revocation consequences (NOT-518, T-2404a)

Revocations now have the consequences listed under Rotation and revocation: a plugin pinned to a revoked key is listed as revoked, and macOS's Settings flags it with Uninstall…; a marketplace's revocation disables the enabled plugins pinned to the key once, when it is first kept, with a notice. The user may enable one again, since the host can't tell a false alarm from malware. Windows and Linux show the flag too (NOT-522).

The feed's `expires` was added after the amendment above (see Expiry). Nothing had shipped with feeds yet, so it is required, and the format stays version 1.

## Amendment (2026-12-27): the marketplace's catalog, version blocks and licenses (NOT-480, NOT-488)

ADR 0032 (the marketplace) and ADR 0033 (payments and licensing) add documents a host checks beside packages and feeds. Each is signed as the rest of this ADR signs: Ed25519, `verify_strict`, a prefix of its own and then RFC 8785 canonical JSON, so no signature can be replayed as another kind. The new prefixes are:

| Prefix                       | Signed by                        | Over                                |
| ---------------------------- | -------------------------------- | ----------------------------------- |
| `notcho-catalog-v1\n`        | a marketplace key                | the `catalog` object                |
| `notcho-block-v1\n`          | a marketplace key                | `{ plugin, versions, reason, at }`  |
| `notcho-unblock-v1\n`        | a marketplace key                | `{ plugin, block }`                 |
| `notcho-license-v1\n`        | a marketplace's license key      | the `license` object                |
| `notcho-license-revoke-v1\n` | a marketplace's license key      | `{ license, reason }`               |
| `notcho-device-v1\n`         | the device key of the app asking | `{ device, licenses, nonce, time }` |

The marketplace keys are the countersigning keys a host ships (above). The license keys are a separate pair it ships beside them (ADR 0033 §3), so a leak of one doesn't forge the other. ADR 0032 also names `notcho-account-v1`, which its accounts define.

### The signed catalog

```json
{
  "v": 1,
  "catalog": {
    "expires": 1799366400,
    "listings": [
      {
        "id": "com.example.focus",
        "developer": "3f2a 91c0 7be4 05d1",
        "version": "1.3.0",
        "notcho": "^1.0.0",
        "url": "https://market.notchonotcho.dev/p/…/focus-1.3.0.notchoplugin",
        "sha256": "sha256:9f86d0…",
        "size": 48213
      }
    ]
  },
  "key": "ed25519:…",
  "signature": "<base64url>"
}
```

- At most 16 MB. `v` other than 1 is refused as needing a newer notcho; any field that doesn't read refuses the whole catalog.
- `key` must be a marketplace key the host ships, and `signature` must verify with it. The marketplace re-signs the catalog daily with `expires` 7 days ahead; once the host's clock reaches `expires` the catalog is refused, as an expired feed is (TUF's freeze attack).
- Each listing is the newest version of a plugin: its `id`, the developer key's fingerprint, and the version's `version`, `notcho`, `url`, `sha256` and `size`, checked as a feed's versions are. Other fields (the listing's name, kind, price, model) pass through unread by the core. The catalog says what to offer; the package's own `notcho.sig`, the pin and the install prompt still decide what installs.

### The revocation list and version blocks

The marketplace serves one revocation list, fetched daily with the catalog from a URL shipped beside its keys. The list itself isn't signed: each entry is, so a mirror can serve it and nobody can forge an entry. As built (NOT-533), every host fetches `https://market.notchonotcho.dev/v1/revocations` anonymously with its daily update checks (`NOTCHO_MARKET_URL` names another marketplace, for development); the catalog is left to the in-app store. Kept entries are never dropped but by an unblock, which is kept itself, so the list needs no time of its own: an older copy changes nothing, and the catalog's `expires` is what bounds a freeze.

```json
{
  "v": 1,
  "revocations": [{ "revoked": "ed25519:…", "signature": "<base64url>" }],
  "blocks": [
    { "plugin": "com.example.focus", "versions": "1.3.0 || 1.3.1", "reason": "malware", "at": 1798329600, "signature": "<base64url>" }
  ],
  "unblocks": [{ "plugin": "com.example.focus", "block": "<the lifted block's signature>", "signature": "<base64url>" }],
  "licenses": [{ "license": "lic_6f1c…", "reason": "refunded", "signature": "<base64url>" }]
}
```

- `revocations` are this ADR's key revocations, kept and acted on as before.
- **A block** withdraws the versions of one plugin that `versions` (an npm range) takes, without revoking the developer's key: ADR 0032 §9's third takedown level. It is kept only when a marketplace key signed it, in the registry beside the revoked keys. A blocked version is refused at install and as an update. An installed plugin whose version a newly kept block takes is disabled once, with a notice giving the reason, as a marketplace's key revocation disables its plugins; the user may enable it again. A version outside the range installs and runs as usual, so the developer's fixed release reaches users. `at` is when the block was made, so a block made again after a lift is a new block.
- **An unblock** (NOT-541) lifts one block, named by its signature. It is kept when a marketplace key signed it, and the host drops that block: its versions install again and stop being flagged, and a plugin the block disabled stays disabled until the user enables it. The kept unblock refuses that block from then on, so an older list replaying it changes nothing; a list's unblocks apply before its blocks.
- **A license revocation** names a license token's `id` (a refund or a chargeback, ADR 0033 §5). It is kept when a license key signed it. A plugin running with that token stops, with a notice.

### License tokens

The token is ADR 0033 §3's: `{ v: 1, license: { id, plugin, kind, versions?, device, issued, expires?, refresh? }, key, signature }`, at most 4 KB. A host checks it offline before running a plugin whose manifest names a marketplace (`license: { marketplace }`, spec §12.2):

1. It parses, `v` is 1, `key` is one of that marketplace's license keys and the signature verifies; `plugin` is the plugin's id. `kind` is `purchase`, `subscription` or `trial`; a subscription or trial must have `expires`, a purchase must not.
2. Its `id` isn't revoked.
3. `device` is this app's device key: an Ed25519 key each notcho app makes once and keeps in the OS keychain, behind a port.
4. The plugin's version is in `versions`, when it is set.
5. Against the time (below): a purchase never ends; a subscription is licensed until 14 days before `expires` (the grace the server adds to the period's end), then in grace until `expires`; a trial runs until `expires`. Past `expires` it has expired.

The time checked is the later of the wall clock and the latest wall-clock time the host has seen, which the registry keeps, so winding the clock back doesn't extend a trial or a subscription. `refresh` is when the host should next ask the server for a fresh token; a token past it still counts.

A refresh request is signed by the device key: `{ v: 1, request: { device, licenses, nonce, time }, signature }`. The device key is inside the signed object, so the server checks the signature before it looks anything up, and `nonce` and `time` stop a replay.

Developer Mode (spec §13.4) skips the check for a plugin side-loaded from the developer's own connection. A package installed normally is always checked, and so is one a guest app hands over: until `handoff.register` carries its token (ADR 0033 §4), a guest's paid plugin doesn't run.

## Alternatives considered

- **Sigstore keyless signing.** It needs online services and an OIDC identity to sign, which hobbyists without CI don't have. Verifying it offline needs a trust root and an inclusion proof. A marketplace may add Sigstore provenance later, as a second kind of countersignature, without changing this format.
- **X.509 code-signing certificates (Authenticode, VSIX signing).** They cost money and need a CA, and identity checks don't fit a free plugin ecosystem. The marketplace countersignature gives the store's vouching without making each developer buy a certificate.
- **minisign's own file format, beside the package.** A separate file gets lost when a package is shared. And minisign signs the whole archive, so a re-zipped package would break the signature. We use the same primitive, inside the package, over per-file hashes.
- **Signing the zip's bytes (CRX3).** It is simpler to check, but it fixes the archive's exact bytes, so a marketplace can't re-pack, and it needs a second pass over the archive beside the per-entry reads.
- **Unsigned packages in developer mode only.** That would break every 1.0 package, see above. It can become the rule later.
- **One key per plugin.** Rotation and revocation would multiply, and a developer would have one more secret per plugin to back up. Pins are kept per plugin anyway.

## Consequences

- **1.0, in this commit.** `notcho_core::package` accepts `notcho.sig` and ignores it. A test in `crates/notcho-core/tests/package.rs` holds the name reserved. Spec §12.1 lists the file, and spec §13.6 describes signing as planned.
- **NOT-472.** `notcho keys`, signing in `notcho pack` (by default when a key exists), and `verify-package` checking signatures.
- **NOT-473.** The core's verification. The registry keeps the pin and the revocations. The `PermissionRequest` carries the developer's fingerprint, whether the package is verified or unsigned, and the countersigning marketplace.
- **NOT-474.** Update feeds carry new versions and revocations.
- **The marketplace (M25)** countersigns, and its public keys ship with the host.
- **Out of reach of this design:** TOFU can't protect the very first install of a tampered package, only later updates. A developer who loses their key without a rotation strands their users' installs.
