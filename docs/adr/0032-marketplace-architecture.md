# 0032. Marketplace architecture

- **Status:** Accepted (the owner chose the recommendations on 2026-12-27; see Decisions)
- **Date:** 2026-12-27
- **Ticket:** NOT-475 (T-2501); leads to NOT-476 to NOT-484 (M25) and NOT-485 to NOT-490 (M26)

## Context

notcho ships two ways: shared plugins that notcho.app runs, and standalone apps that `notcho build --app` makes around one plugin ([ADR 0030](0030-standalone-apps-share-one-notch-through-a-hosting-handoff.md)). The marketplace (M25, paid listings in M26, proposed in [ADR 0033](0033-payments-and-licensing.md)) lists both in one catalog. It has to fit what is already built:

- **Signed packages** ([ADR 0031](0031-signed-plugin-packages.md), spec §13.6). Developers sign `notcho.sig` with an Ed25519 key in their OS keychain. A marketplace adds a `countersignature` over `notcho-marketplace-v1\n` and the statement. The host ships with the marketplace public keys, pins the developer key on first install and refuses updates from any other key. Revocations are `{ revoked, signature }` entries, signed by the revoked key or a marketplace key. A marketplace revocation also disables the plugins pinned to that key.
- **Update feeds** (ADR 0031's amendment). A feed is signed with the developer key and expires after at most 365 days (30 by default). ADR 0031 says a marketplace serves the developer's own feed as it is, because only the developer key can sign it, and adds its own revocations to the feed's `revocations` and to its own list.
- **Standalone apps** update themselves through their own Sparkle 2 appcast (macOS), signed with the developer's EdDSA key. The `.notchoplugin` inside the app is covered by the app's code signature. A plugin handed to the host must be signed.
- **The CLI** already has `notcho keys`, `notcho pack` (signs when a key exists), `notcho feed` and `notcho build --app [--os windows|linux] [--dmg --appcast]`. `notcho publish` is NOT-483 (T-2509).
- **Engineering rules** (spec §3): the logic is in the Rust core behind ports, and the native code stays humble. `notcho_core::package`, `signature`, `trust` and `feed` already hold every package and feed check.

The owner decides the hosting account, the domain, costs and the legal terms (NOT-476). So this ADR presents options and recommends one, but doesn't settle them. Every price below is an estimate from memory, not checked against current price lists. Verify each one before choosing.

## Decision (proposed)

### 1. Backend stack and hosting

Four options. Each one stores files in an object store behind a CDN (§3), so they differ in where the API, the database and the review worker run.

| Option                          | API and database                                                                                                  | Review worker (runs `notcho`)                                      | Strengths                                                                                      | Weaknesses                                                                                           |
| ------------------------------- | ----------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------- |
| **A. Edge platform**            | Cloudflare Workers (TypeScript) and D1 (SQLite)                                                                   | Needs a separate container (Cloudflare Containers or another host) | Cheapest at both scales, no servers, R2 and the CDN built in                                   | The Rust checks don't run in Workers without a WebAssembly port. Lock-in. D1's size and query limits |
| **B. Backend-as-a-service**     | Supabase (Postgres, auth, storage) with edge functions                                                            | A separate container                                               | Auth, row-level security and an admin UI ready-made                                            | Package logic still lives outside it. Auth and storage are tied to the vendor. Egress is priced      |
| **C. Containers (recommended)** | One Rust service (axum and sqlx) on a managed container platform (Fly.io, Render or similar) and managed Postgres | A second process of the same image                                 | Reuses `notcho_core`. Portable (a container and Postgres run anywhere). Simple to reason about | Some operations work: deploys, migrations, backups (managed Postgres covers backups)                 |
| **D. One VPS**                  | The same Rust service and Postgres on one Hetzner-class VM                                                        | Same VM                                                            | Cheapest fixed cost and full control                                                           | The owner runs backups, patches and failover. One machine is a single point of failure               |

**Recommended: C.** The reasons:

- **One verifier.** The review worker and the signer call `notcho_core::package`, `signature`, `trust` and `feed`, the code the host runs at install. The store can't approve a package that hosts refuse, and a check added to the core reaches the store too. Option A would need those crates built for WebAssembly, or a second copy of the checks in TypeScript that could drift.
- **Postgres covers the rest:** accounts, listings, the queue, ratings and search (§6). That leaves no second datastore to run.
- **Files on Cloudflare R2 behind its CDN**, whichever option the API uses. R2 charges nothing for egress (estimate, verify), and standalone app builds make downloads the largest cost. S3 with CloudFront charges about $0.085/GB.
- **Countersigning runs in its own signer process.** The key sits in a cloud KMS that supports Ed25519 (Google Cloud KMS does; whether AWS KMS does is to verify), or in a YubiHSM-class device. The key can't be exported, and the signer signs only versions a reviewer approved (§4).

Option A becomes better if the review worker ever runs as WebAssembly and costs matter more than portability. Option D suits a solo owner willing to do the operations work.

### 2. Accounts and auth

- **Users need no account to browse, install or update.** The app and the website read the catalog anonymously. An account is needed only to rate, review or report (and, in M26, to buy).
- **Sign-in.** Email magic links plus OAuth (GitHub; Apple and Google for users). Developer accounts need two factors (a passkey or TOTP) before they can publish.
- **TOTP recovery (NOT-529, 2026-12-28).** Turning TOTP on shows ten single-use recovery codes once (80 random bits each, stored as their SHA-256, like every other secret here). With a session, one code turns TOTP off so it can be set up again; making new codes needs a fresh TOTP code and drops the old set. Using a code is one conditional delete, so two requests with one code can't both pass, and wrong codes count against the TOTP tries. A lost authenticator is thus recovered without staff, while publishing still needs a linked signing key the attacker doesn't hold. A reset ends the account's other sessions and API tokens and mails the account a notice (NOT-536), so a stolen code can't quietly ride on tokens made before.
- **Developer profile:** display name, a verified email, an optional website, and an optional **verified domain**. A DNS TXT record proves the domain and gives the badge "Verified domain: example.com".
- **The CLI** signs in with the OAuth device authorization grant ([RFC 8628](https://www.rfc-editor.org/rfc/rfc8628)): `notcho login` shows a code and opens the browser. It gets a scoped API token (`publish:<listing>` or `publish:*`), kept in the OS keychain beside the signing key.
- **CI** uses a scoped, revocable token, or later trusted publishing: a GitHub Actions OIDC token exchanged for a short-lived publish token, as npm does (spec §22 already publishes npm packages this way).
- **Linking a signing key.** `notcho keys link` signs a server nonce with the developer key, over a new prefix `notcho-account-v1\n` and `{account, nonce}`. The account keeps the public key. An upload is accepted only when its `notcho.sig` is signed by a linked key, or by a key that a linked key's rotation chain reaches. A rotation then links the new key without another challenge.
- **Plugin ids** are reverse-DNS and claimed by the first listing that publishes them. When an id falls under a verified domain (`com.example.*` and `example.com`), only that domain's account can claim it. An id stays claimed after its listing is removed, so nobody else can reuse it.

### 3. Storage and CDN

| Bucket / path                            | Contents                                                                                                   | Access                                                                                                     |
| ---------------------------------------- | ---------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- |
| `quarantine/` (private)                  | Raw uploads, until review                                                                                  | Uploaded through a presigned URL. Read only by the worker and reviewers                                    |
| `p/<id>/<version>/<sha256>.notchoplugin` | Countersigned plugin packages                                                                              | Public through the CDN, immutable, cached forever. The hash in the path makes each URL hold one fixed file |
| `a/<id>/<version>/<os>/<file>`           | Standalone app builds: DMG on macOS, the zip or installer on Windows, the zip, AppImage or `.deb` on Linux | Public through the CDN, immutable                                                                          |
| `f/<id>.json`, `a/<id>/appcast.xml`      | The developer-signed update feed and Sparkle appcast, served as uploaded                                   | Public, cached briefly (5 minutes)                                                                         |
| `m/<listing>/…`                          | Screenshots and icons, re-encoded by the worker                                                            | Public through the CDN                                                                                     |

A pulled version's files are removed from the public paths and kept privately for 1 year, for investigations (§10). Packages are at most 20 MB (§12.1). Standalone builds get a cap of 200 MB, which the owner should confirm.

### 4. The pipeline: upload, automated review, human review, countersign, publish

Each version moves through these states: `uploaded → checking → rejected | queued → in review → rejected | approved → countersigned → published` (later `pulled`). Each move is a row in an append-only audit log.

1. **Upload** (`notcho publish`, §8). The CLI creates a draft version with its listing metadata, uploads the files to the presigned URLs, then commits the draft. Uploads can be resumed. Files over the caps are refused before upload, by the size the CLI declares, and again on commit.
2. **Automated review** (worker; NOT-479, T-2505). Each check reports pass, warn or fail, and the CLI and the dashboard show them:
   - the package rules of §12.1 and the manifest of §12.2, through `notcho_core::package`, the checks `notcho validate` runs;
   - the signature through `notcho_core::signature`. The package must be signed, by a linked key or a rotation from one;
   - `id` matches the listing, `version` is above every published version, and `engines.notcho` reads;
   - permissions, and the change from the previous version. A new permission, a new network host or a new background capability sends the version to human review;
   - a static scan of `index.js` for disallowed patterns (attempts to escape the sandbox, minified payloads above a size, obfuscation markers, known-bad hashes). The rule list is versioned, and a hit warns rather than fails, since the sandbox (§13.2) is the real boundary;
   - standalone builds: for an app, the plugin package bundled inside it must be one this pipeline already approved (byte-identical, by hash), a malware scan (ClamAV; a commercial multi-engine scanner if the budget allows), the code signature (macOS through `rcodesign` on Linux, notarization ticket stapled; Windows Authenticode through `osslsigncode`), and the bundle id and version matching the manifest's `app`.
3. **Human review queue.** A version a check flagged goes to the queue, oldest first, with the scan results, a diff of the manifest and permissions against the last approved version, and a source diff of `index.js` (pretty-printed). The reviewer approves or rejects it with a reason, which the developer sees. Proposed: every first version, and every version that adds a permission or flags a check, goes to a human. Other updates may be auto-approved once a listing has 3 clean releases (open question 5).
4. **Countersign** (NOT-480, T-2506). The signer takes the approved version's statement (which has the files' hashes), checks them against the quarantined bytes, signs `notcho-marketplace-v1\n` and the canonical statement, and writes `countersignature` into `notcho.sig`. Only `notcho.sig` changes, and the developer's signature stays valid, because it covers the other files, not the zip (ADR 0031: "Why hash the files"). The package is re-zipped and copied to `p/…`.
5. **Publish.** The listing's catalog entry gets the version, the CDN path, `sha256` and `size`. The feed needs one more step: a countersigned package has new bytes, so the developer's feed must name its new `sha256` and `size`. `notcho publish --wait` (or a later `notcho publish --feed`) downloads the published package's hash, re-signs the feed locally with `notcho feed`, and uploads it. The marketplace can't sign the feed itself (ADR 0031).

**Built (NOT-479, 2026-12-27).** Steps 2 and 3 are in `services/marketplace` (spec §5.5), with these deviations from the plan above:

- The states are `pending` (uploaded, not yet checked; there is no separate draft, commit or `checking`), `in_review` (`queued` and `in review` are one: every version goes to a reviewer, Decisions 5), `rejected`, `approved` and `published`; there is no separate `countersigned` (NOT-480, below). A version's package and each of its builds are reviewed and logged on their own, and a build is approved only after its version.
- The worker is a function the service runs every minute over the store's `pending` rows, not a separate queue. The id, the version and the linked key are checked at upload, as before; the worker checks again that the package reads and its signature verifies.
- The static scan's rule list (version 1) is `eval`, `Function`, addresses on hosts `network.hosts` doesn't declare, many escapes, long base64 runs and scripts over 1 MiB. Known-bad hashes came with rules version 3 (NOT-532): a list the operator keeps in a file (`MARKET_KNOWN_BAD`), matched against the uploaded file and its `index.js`, and they fail rather than warn.
- The malware scan (ClamAV's `clamscan`) runs on packages too. A scan that can't run warns rather than holding the upload, since a reviewer sees every version.
- For an app build, the bundled package must be its version's package by hash (the uploaded one, or once the version is published the countersigned one, NOT-480), and only a zip is looked into; a disk image is left to the reviewer. The bundle id and version are checked against the manifest's `app` (the single-app config and a macOS Info.plist) since NOT-532. The code signature goes through a `CodeSigning` port whose adapter only looks for a signature in pure Rust on Linux (a macOS app's `_CodeSignature` and stapled ticket, a Windows PE's Authenticode certificate) and warns when there is none; validating the chains and notarization (`rcodesign`, `osslsigncode`) is a verifier for that port later, so no new tool is in the service yet.
- The reviewer's diff is the permissions and network hosts against the last approved version, and since NOT-532 `index.js` pretty-printed and diffed line by line against that version's.
- With several instances, each claims a file in the store before scanning it (NOT-532), so only one scans it. The developer is mailed each decision.
- Reviewers are an account flag only an admin sets, in the database.

**Built (NOT-480, 2026-12-28).** Steps 4 and 5, §3's public paths, §5 and §9's third level are in `services/marketplace` (spec §5.5), with these decisions:

- There is no `countersigned` state: one store change countersigns-and-publishes, setting the version's `sha256`, `size` and path to the countersigned package's (the log row, actor `signer`, keeps the uploaded hash). The worker is a function the service runs every minute after the checks.
- The marketplace key is a `Signer` port. Until the KMS adapter exists, it reads a 32-byte seed from a file (`MARKET_SIGNING_KEY`), a shortcut marked in the code.
- A build approved before its version was published bundles the uploaded package, so it is rejected once the version is countersigned (the bundle check runs again at publishing, by hash). Developers follow the order below: publish the plugin, then build the app with the countersigned package.
- The service serves `p/…` and `a/…` from the blob store until R2's CDN does; a published version's and build's views carry the `url`.
- The catalog is signed with `expires` 7 days ahead (so "re-signed daily" holds), cached 5 minutes, one channel (Decisions 6). Since NOT-534 each instance keeps the catalog and the revocation list it built until a generation number in Postgres moves (triggers move it with each change they are built from, in the same transaction) or an hour passes, so it neither queries nor signs per request, several instances stay in step, and nothing needs a worker to pre-build it. It lists plugin and both-kind listings only, without the extra fields (name, kind) the core passes through.
- Blocks are `POST /v1/listings/{id}/blocks`, by one reviewer, kept append-only (NOT-534 added the process below, §9). `GET /v1/revocations` has the blocks; key and license revocations come with the features that make them.
- Feeds are `PUT` and `GET /v1/listings/{id}/feed`, kept in Postgres rather than at `f/<id>.json`, since the blob store's paths are write-once. A feed must pass the host's own check (`FeedFile::verify`) and be signed by a linked key or a rotation from one. The marketplace's revocations aren't added to the feeds it serves yet.

**Standalone apps and the countersignature.** The plugin inside a standalone app is covered by the app's code signature, so the marketplace can't add a countersignature to it afterward. The proposed order is: publish the plugin first, receive the countersigned package (`notcho publish` saves it), run `notcho build --app` with that package, then publish the app build. Step 2 checks that the app bundles the approved package. That way, the handoff's host sees the marketplace's countersignature too.

**Built (NOT-549, 2026-12-29).** That order works end to end. `notcho publish --wait` (and `--feed`) saves the countersigned package over `<id>-<version>.notchoplugin` in the project; `notcho pack`, which `notcho build --app` runs, keeps that file while the package it packs has the same developer signature (the files are unchanged), so the app bundles the countersigned bytes; and `notcho publish <os>=<file>` uploads only the builds of a version the marketplace has already. A new build replaces a `rejected` one for the same version and system. The store checks that a version is newer than every other as it inserts it, under the listing's row lock, so two uploads at once can't both pass. An upload whose quarantined file is gone is rejected rather than retried every minute, and so is an approved build whose version was pulled.

**Built (NOT-550, 2026-12-29).** The publishing step, too, rejects an approved version or build whose quarantined file is gone, and mails the developer, as it does each of its rejections (NOT-553); a blob store that is down still leaves it for the next run. `notcho publish --wait` waits for the builds it uploaded as well as the version, and exits 1 when one is rejected. A file kept by an upload that then loses a race to the store stays in quarantine: it isn't deleted, because identical bytes share a path and another upload may be about to name it. A sweep of quarantine files no row names, after a day, waits for R2, which can list them.

### 5. The signed catalog, revocations and freshness

- **The catalog index** is one JSON document per channel (`stable`, `beta`). For each listing it gives the newest version per platform: `id`, `version`, `notcho` range, package `url`, `sha256`, `size`, the developer key's fingerprint, and the kind (`plugin`, `app`, or both). It is signed with the marketplace key over a new prefix `notcho-catalog-v1\n`, and `expires` 7 days ahead, re-signed daily. The in-app store reads its updates from it. Store updates then don't depend on the developer re-signing a feed every 30 days, and a stale or replayed catalog stops being trusted when it expires. The package's own `notcho.sig` and the pin rules stay the gate at install.
- **The revocation list** (`/v1/revocations`) has the `{ revoked, signature }` entries of ADR 0031, the same entries added to the feeds the marketplace serves. Hosts fetch it with the catalog, daily, from a URL shipped beside the marketplace keys.
- **This needs an ADR 0031 amendment** (part of NOT-480): the `notcho-catalog-v1` and `notcho-account-v1` prefixes, and per-version blocks (§9).

### 6. Search

Postgres full-text search: a `tsvector` per listing over the name (weight A), the summary (B), the description and keywords (C), one per language with that language's text-search configuration, plus `pg_trgm` for typos and prefixes. Results are ranked by text match, then a quality score (a Wilson lower bound of the ratings, recent installs, verified badges). Filters: kind, category, platform, permissions, price (M26). That serves up to tens of thousands of listings. A separate engine (Meilisearch or Typesense) is a later option, fed from Postgres, if search ever needs to be faster or richer.

### 7. Public API (used by the app, the CLI and the website)

JSON over HTTPS at `https://api.<market domain>/v1/`. Reads are anonymous and cached at the CDN. Writes need a bearer token. Errors are `{ error: { code, message } }` with stable `code`s.

```text
GET  /v1/catalog?channel=stable                    signed catalog index (§5), CDN-cached
GET  /v1/revocations                               signed revocation entries
GET  /v1/listings?q=&kind=&category=&platform=&page=   search
GET  /v1/listings/{id}                             listing, versions, permissions, screenshots
GET  /v1/listings/{id}/versions/{version}          one version: url, sha256, size, review state
GET  /v1/listings/{id}/reviews?page=               ratings and reviews
GET  /v1/developers/{handle}                       developer page
POST /v1/listings/{id}/reviews                     user token: rate and review (one per account, editable)
POST /v1/reports                                   user token or email: report a listing or review
POST /v1/auth/device | /v1/auth/token              CLI sign-in (RFC 8628)
POST /v1/keys/link                                 link a signing key (challenge and signature)
PUT  /v1/listings/{id}                             developer: create or edit listing metadata
POST /v1/listings/{id}/versions                    developer: draft a version, get presigned upload URLs
POST /v1/listings/{id}/versions/{v}/commit         developer: start review
GET  /v1/listings/{id}/versions/{v}/review         developer: check results and reviewer notes
PUT  /v1/listings/{id}/feed                        developer: upload the re-signed feed
POST /v1/listings/{id}/versions/{v}/pull           developer or staff: pull a version
```

- **Versioning.** Changes inside `v1` are additive only: new fields and endpoints, and clients ignore fields they don't know. A breaking change becomes `/v2`, and `/v1` stays at least 12 months after the last host that uses it was released, since hosts update slowly.
- **Changes from NOT-478.** Until the R2 adapter brings presigned URLs, uploads go through the API: `POST /v1/listings/{id}/versions` takes the package itself and answers the `pending` version (no separate commit), and `PUT /v1/listings/{id}/versions/{v}/builds/{os}?file=<name>` takes an app build. Files are kept under `quarantine/<sha256>`, through a folder for now. Search takes `kind`, `category` and `page`; `q` and `platform` come with search (§6).
- **Two additions from NOT-477.** `POST /v1/keys/challenge` gives the single-use nonce that `/v1/keys/link` signs, and `/v1/auth/token` answers errors in OAuth's form (`{ error }`, RFC 6749 §5.2), as RFC 8628 requires.
- **Clients identify** as `User-Agent: notcho/<version> (<os>)`, which the API uses for compatibility and limits. No user or device id is sent.
- **Limits.** Per-IP rate limits on reads that bypass the cache, per-token limits on writes, and a cap on uploads per developer per day. What anyone can create without an account (sign-in links, device grants, GitHub states) is limited per client IP (NOT-529).
- **Client IP behind a proxy (NOT-529, 2026-12-28).** `X-Forwarded-For` is believed only from peers listed in `MARKET_TRUSTED_PROXY` (none by default), read from the right: the first address that isn't a trusted proxy is the client, since only the entries the proxies appended can't be forged. Addresses or CIDR ranges (NOT-536), for platforms whose proxies come from a range. The limiter windows are in Postgres (NOT-536), so every instance shares them and a restart keeps them.

**The website (NOT-481, 2026-12-28).** Decisions 2 puts it in the service, at its origin. It is built as server-rendered HTML in the service's own crate (`services/marketplace/src/web`), not as a TypeScript app built to static files:

- **Why.** The pages call the rules in-process, as the API's routes do, so there is no second client of the API to keep in step, no build step and no JavaScript, and the tests run on the same fakes. A static app would keep its bearer token where scripts can read it; a server-rendered site keeps the session in a cookie scripts can't.
- **Sessions.** Signing in on the website stores the session token in the cookie `__Host-session` (`Secure`, `HttpOnly`, `SameSite=Lax`, `Path=/`, 30 days). The API still takes bearer tokens only, so cookies never authorize an API call.
- **CSRF.** Every website request but a safe method must carry an `Origin` that is the site's own; others get 403. `SameSite=Lax` is the second layer. GitHub sign-in keeps its OAuth state in a 10-minute cookie (`__Host-github`) that the callback must match, so a callback link from someone else's sign-in doesn't sign the browser in to their account. The GitHub OAuth app's callback URL is the website's `/sign-in/github/callback`; `GET /v1/auth/github/callback` stays as it was.
- **Headers.** Pages send a Content Security Policy that loads only the stylesheet and `https:` images and posts forms only to the site, `Referrer-Policy: no-referrer` (sign-in and device addresses carry secrets), `nosniff` and `Cache-Control: no-store`.
- **Styling.** One stylesheet (`services/marketplace/web/style.css`, embedded in the binary) with the colours, radius and fonts as CSS variables, a dark scheme, and visible focus; the brand is only the name, until the owner chooses a direction.
- **Not built yet:** text search (§6; the search API takes `kind`, `category` and `page`), developer pages (`GET /v1/developers/{handle}` isn't built and accounts have no handle), a `notcho://` install link (hosts don't handle one; the in-app store is NOT-482), rating, reviewing and reporting from the website, reviewer and moderator pages, editing the profile and verifying a domain, a QR code for TOTP, and coming back to `/device` after signing in.

### 8. The in-app store and `notcho publish`

- **In-app store** (NOT-482, T-2508). The catalog client is in the core, behind the network port, like the feed checks (spec §3.3): it fetches and verifies the catalog and revocations, searches through the API, and downloads a package by `url`, checking `sha256` and `size`. The package then takes the normal install path (§12.3): signature check, pin rules, the permission prompt with "Verified by `<marketplace>`". Hosts only render. A standalone app's listing offers "Download app", which opens the build's page in the browser. A listing that offers both also has "Install in notcho".
- **Built (NOT-482, 2026-12-28)** in the core and every host (spec §13.6), with these deviations: the catalog is fetched when the store opens and kept until it expires, and searched in the core, not through the API; listings are those of the signed catalog only (its optional `name`, `summary`, `category`, `domain`, `rating` and `permissions`, which the marketplace doesn't emit yet). A standalone app's "Download app" and "Install in notcho" aren't built: the catalog lists plugins only. No host ships a marketplace key yet (`notcho_core::store::MARKETPLACE_KEYS`), so the store says it is unavailable rather than show unverified listings.
- **`notcho publish`** (NOT-483, T-2509): `notcho login` once, then `notcho publish [--channel beta] [--app] [--notes file]` packs if needed and requires a signature. It reads the listing metadata from `notcho.json` and an optional `listing/` folder (descriptions per language, screenshots), uploads, prints the automated results, and with `--wait` waits for review, saves the countersigned package and re-signs the feed. Exit codes: 0 published, 1 rejected, 2 waiting for human review. As built (NOT-483, NOT-534), `--wait` waits through human review too; 0 published, 1 rejected or failed, and 3 when Ctrl-C stops it before review is over (2 is the CLI's usage error). `notcho publish --feed` re-signs and uploads the feed for a published version without uploading anything else, since feeds expire after 30 days.

### 9. Ratings, reports, takedowns and revocation

- **Ratings and reviews** (NOT-484, T-2510): 1 to 5 stars and optional text, one per account per listing, editable. A rating takes an account at least 7 days old with a verified email. The developer can reply once per review. Reviews can be reported. A sudden burst of ratings on one listing holds them for moderation.
- **Reports:** malware or security, impersonation or trademark, copyright (a DMCA-style notice), spam, privacy, other. Each report lands in the moderation queue with the listing, its version and the reporter's contact.
- **Takedown levels**, from least to most severe:
  1. **Delist.** The listing disappears from search and the catalog. Installed copies keep running and get no store updates.
  2. **Pull a version.** Its files leave the CDN, and the catalog falls back to the previous version.
  3. **Block a version (needs the ADR 0031 amendment).** A marketplace-signed entry `{ plugin, versions, reason }` in the revocation list. Hosts disable those versions only, with a notice, without revoking the developer key. Today's only tool is revoking the key, which would disable all of an honest developer's plugins over one bad version.
  4. **Revoke the key** (ADR 0031). For malware or a stolen key: nothing it signed installs, and its installed plugins are disabled once.
- **Process.** Each takedown records a reason, which the developer sees (a statement of reasons, as the EU's Digital Services Act expects), and the developer can appeal once to a different reviewer. Levels 3 and 4 need a second staff member to confirm, or a single person can act in an emergency and a second one review it within 24 hours.

**Built (NOT-484, 2026-12-28)** in `services/marketplace` (`community`, spec §5.5), with these deviations:

- Ratings and reviews are one record: stars with an optional text of up to 2000 characters. A verified email is any account's email (only verified ones are stored). Burst detection isn't built; reviews can be reported and hidden.
- Reports take a signed-in account, not an email alone, and are limited to ten an hour per account. The reporter's contact is their account's email.
- Moderators are the reviewers of §4. Delisting (level 1) and hiding a review are one endpoint (`POST /v1/moderation/takedowns`), each with a reason in an append-only moderation log, beside the report decisions. A delisted listing also leaves the catalog.
- Blocking a version (level 3) has one way and one record: NOT-480's `POST /v1/listings/{id}/blocks`, whose signed `notcho-block-v1` entry in the append-only `version_blocks` (with the reviewer, the reason and the time) is what the revocation list and the catalog read. The takedown endpoint has no `block` action, so a block can't be logged without being signed, or signed twice. Appeals and lifting a delisting or a hidden review aren't built.

**Built (NOT-534, 2026-12-28)**, the block process and level 2:

- **Second-person confirmation.** Every block takes effect at once, as the emergency path above, rather than waiting for a second reviewer: a block exists to stop a harmful version, and an unconfirmed one that waited would leave it installing. A second reviewer (not the one who blocked) confirms it, and `GET /v1/moderation/blocks` lists the blocks waiting for one. Since NOT-541 a block neither confirmed nor lifted a day after it was made is listed as `overdue`, and the reviewers are mailed of each new block (below). Decisions 4 leaves the second approval for key revocations (level 4) open, and they aren't built.
- **Appeal and unblock.** The developer appeals a block once; a reviewer other than the one who blocked answers it, upholding or lifting it. Any reviewer may lift a block no appeal waits on. Each step (`confirm`, `appeal`, `uphold`, `lift`) is `POST /v1/listings/{id}/blocks/{block}/{action}` with a reason, a row of the append-only `block_events`, once per block. A lifted block leaves the revocation list and the catalog; hosts that kept it keep refusing that version until a signed unblock entry exists, which the core doesn't read yet (NOT-541 added it, below). The developer reads each block with its history among their takedowns.
- **Pull (level 2).** `POST /v1/listings/{id}/versions/{version}/pull` with a reason, by the developer or a reviewer: the version becomes `pulled` (logged like a review decision), the catalog falls back to the version before it and its files are no longer served (they stay in the blob store, for the retention of §10). Installed copies keep running.
- **Delisted listings** take no new feed (403 `delisted`), and their feed and files aren't served: installed copies keep running and get no updates.

**Built (NOT-541, 2026-12-28)**, what the block process left open:

- **Unblocks.** The revocation list carries an unblock for each lifted block, `{ plugin, block, signature }` signed by the marketplace key over `notcho-unblock-v1\n` and `{ plugin, block }`, `block` being the lifted block's signature. The core keeps it when a marketplace key it knows signed it and drops that block: its versions install again and Settings stops flagging them, but a plugin the block disabled stays disabled until its user enables it, as after a block. Ordering: a block now signs `at`, when it was made, so each block is unique, and the kept unblock refuses its block from then on; a replayed older list can't bring the block back, and a block of the same versions made again later is a new block. The list's unblocks apply before its blocks. The service signed the unblocks as it built the list; since NOT-542 it signs each once, as the block is lifted, and stores it.
- **The 24 hours.** An unconfirmed block past 24 hours is listed as `overdue` (`GET /v1/moderation/blocks` and every block read), not lifted: lifting it unreviewed would let a harmful version install again because reviewers were slow, and the confirmation is the check on the first reviewer, not on the version.
- **Mail** (the Mailer port's notice). The developer is mailed each block, confirmation, answer to their appeal, lift and pull, with the reason; the reviewers, at the address `MARKET_REVIEWERS` names (none mails no one), each new block waiting for a second reviewer and each appeal.
- **Delisted listings** take no upload either, of a version or a build (403 `delisted`).
- **Pulled versions in feeds.** The feed is the developer's signature, so the marketplace can't leave a version out or re-sign it without making its own key a feed signer, which would let a marketplace compromise push updates to plugins it doesn't host. Instead a feed that lists a pulled version isn't served (404) until the developer uploads one without it, and such a feed is refused (400 `invalid_feed`). Hosts get no feed for a while rather than one whose newest version 404s, and the pull's mail tells the developer to sign a new one.
- The catalog is kept as its serialised JSON, served without being cloned or serialised per request. The CLI's User-Agent names the OS as the app's client does (`macos`, `windows`, `linux`).

**Built (NOT-542, 2026-12-28)**, what NOT-541 left open:

- **Unblocks are signed once**, as the lift is taken, and kept with it (`block_events.unblock`, migration 0018); a lift the signer can't sign isn't taken. Building the revocation list signs nothing, so it makes no KMS call once KMS signs.
- **Overdue reminders without a scheduler.** The reviewers are mailed once of each overdue block, when the revocation list is next built: every host fetches the list daily, and an instance builds it again once the store's generation moves or an hour passes, so a reminder goes out within about an hour of the block falling overdue. `block_reminders` records each one sent, an insert only one instance wins. A reviewer's request was the other trigger considered, but it fires only when a reviewer is already looking, which is when a reminder matters least.
- **`notcho publish --feed <version>`** re-signs and uploads the feed for another published version, so a developer whose newest version was pulled drops it without checking out an older one. A `pulled` version, the pull's mail and the 400 `invalid_feed` refusal of a feed listing one each name that command.
- **Kept unblocks are not pruned**, on hosts or in the list. A block carries no expiry and the revocation list isn't signed as a whole, so any older list that carried a block brings it back to a host that dropped its unblock; there is no point after which a replay can't. In the list, every block was served (it is served the moment it is made, and its signed entry is shown to its developer), and a host offline since still keeps it until it reads the unblock. An unblock is a few hundred bytes and lifts are rare; a block expiry would be the change that lets both prune.

**Built (NOT-548, 2026-12-29)**, security fixes:

- **A reviewer's actions take a fresh TOTP code.** A session comes from an emailed link or GitHub, one factor, and TOTP being on doesn't make it two. Every reviewer's and moderator's change (a review decision, a block, a block's `confirm`, `uphold` or `lift`, a pull of another account's version (NOT-551), a report's decision, a takedown) takes a `code` in its body, checked like the step-up that makes an API token: each time step works once and counts against the account's TOTP tries, so a reviewer acts at most once a time step (30 seconds) and ten times in 15 minutes. That is enough for the review volume expected at launch; a step-up recorded on the session for some minutes (a new column on the session) is the way out if it isn't. Reads take none.
- **A block applies to everything served.** A version a block takes (not lifted) leaves the listing's page, its files under `p/` and `a/` answer 404, and its approved app builds aren't published until the block is lifted: standalone apps never read the revocation list, so the block would otherwise do nothing for them. The blocks not lifted are kept by the store's generation, like the catalog (NOT-551), so these reads don't read every block per request.
- **Downloads are cached 5 minutes**, not a year as `immutable`: a pulled or blocked file must leave a CDN's cache soon, and an app build's path names its version, not its content.
- **Community writes take a session.** Rating, deleting a review, replying, reporting and reading a listing's takedowns refuse API tokens, which are publish-scoped for the CLI.
- **The device page** (`notcho login`) no longer fills the code in from its link: the developer types it (RFC 8628 §5.4), and the page shows what the link's request asks for and how long ago it started. A typed code is shown the same way, as a second step before the TOTP code and the approval (NOT-551). Each lookup of a code counts against a limit per account and per connecting IP, so a signed-in user can't probe codes for the scopes of others' requests (NOT-552); approving or denying counts as a lookup too, so nobody can deny guessed codes to cancel others' `notcho login` (NOT-554).
- **The signature check reads an `.exe` as a stream**, keeping its headers and the certificate's header only, and doesn't inflate one larger than a build may be or compressed over 100 to 1.
- **The folder blob store** writes each file under its own random temporary name before renaming it into place, so two writers of one path can't rename each other's half-written file.

### 10. Data retention and privacy

| Data                                              | Why                           | Kept                                                                                                                                                                                                                    |
| ------------------------------------------------- | ----------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Account: email, name, OAuth subject, 2FA          | Contract                      | Until deletion, then 30 days in backups                                                                                                                                                                                 |
| Developer: profile, linked keys, verified domains | Contract, public listing      | While listings exist. Keys and claimed ids are kept, to stop reuse                                                                                                                                                      |
| Listings, versions, review results, audit log     | Contract, security            | Listings until removed. Audit log 3 years                                                                                                                                                                               |
| Pulled or rejected uploads                        | Security investigations       | 1 year, private                                                                                                                                                                                                         |
| Ratings, reviews, reports                         | Contract, legitimate interest | Until deleted. Deleting the account makes its reviews anonymous ("deleted user"). Decided reports and hidden reviews: 1 year after the decision, private; the moderation log, part of the audit log, keeps the decision |
| Request logs with IP addresses                    | Security, abuse               | 30 days                                                                                                                                                                                                                 |
| Download counts                                   | Rankings, developer stats     | Aggregated per day per version and country, with no IP or device id                                                                                                                                                     |

- **No tracking.** The app and the site set only essential cookies (the session), so no consent banner is needed, and no third-party analytics run.
- **GDPR basics.** A lawful basis for each row above. Users can export their data and delete their account from settings. Hosting vendors sign data processing agreements. EU data is stored in the EU, or transferred under the standard contractual clauses. A privacy policy and the records of processing go with NOT-476.
- **Published packages stay on users' machines.** Deleting an account delists its listings, but can't recall installed copies, and the claimed ids and keys stay reserved.

### 11. One catalog for shared plugins and standalone apps

A listing is keyed by its plugin `id` and has a `kind`: `plugin` (a `.notchoplugin` for notcho.app), `app` (standalone builds per OS), or both. The metadata, ratings and developer are shared, and each version holds the package, the app builds, or both. The permissions shown come from the manifest either way, since a standalone app runs the same sandboxed plugin. Categories, search and the developer page cover both kinds, and filters separate them.

### 12. Rough monthly cost (estimates, verify)

Assumptions:

- **Small:** 5,000 active hosts, 200 listings, 50 developers, 30,000 package downloads (average 0.5 MB) and 3,000 app downloads (average 60 MB), about 200 GB of egress, 20 GB stored.
- **Medium:** 100,000 active hosts, 2,000 listings, 500 developers, 1M package downloads and 60,000 app downloads, about 4 TB of egress, 300 GB stored.

Catalog fetches are cached at the CDN in both cases.

| Option                                                          | Small, per month | Medium, per month | Notes                                                                |
| --------------------------------------------------------------- | ---------------- | ----------------- | -------------------------------------------------------------------- |
| A. Workers, D1 and R2, plus a container for the worker          | ~$10–30          | ~$40–120          | Workers paid plan ~$5; R2 ~$0.015/GB-month stored, no egress fee     |
| B. Supabase Pro, plus R2 and a container                        | ~$40–60          | ~$100–250         | Pro ~$25 with compute add-ons as it grows                            |
| **C. Containers, managed Postgres, R2 and a KMS (recommended)** | ~$40–80          | ~$150–350         | 2 small machines ~$5–30 each; Postgres ~$20–70; KMS ~$1–5; R2 ~$1–10 |
| D. One VPS and R2                                               | ~$15–30          | ~$50–120          | Hetzner-class VM ~€5–40; backups the owner runs                      |
| Same S3 and CloudFront, for comparison                          | +~$15            | +~$350            | Egress ~$0.085/GB                                                    |

For all options, add: the domain (~$15 a year), transactional email (~$0–20), error monitoring (free tier to ~$30), and a multi-engine malware scanner if wanted (commercial plans can cost hundreds a month; ClamAV costs nothing). The largest real cost at either scale is **human review time**, not infrastructure.

### 13. Threats and abuse

| Threat                                                      | Mitigation                                                                                                                                                                                                                                                                             |
| ----------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Malware uploaded as a plugin or an app                      | Automated checks plus a human review of first versions and of new permissions. The sandbox and permissions (§13) limit what it can do. Revocation disables it                                                                                                                          |
| Bait and switch: a clean v1, then a malicious update        | Every version is checked. A new permission goes to a human. Auto-approval only after clean releases and with an `index.js` diff score. Blocking a version (§9)                                                                                                                         |
| Developer account taken over                                | Two factors to publish. An upload must be signed by a linked key, and hosts accept updates only from the pinned key, so a stolen account alone can't push code to existing users. Changing a linked key needs two factors and a 72-hour notice by email                                |
| Developer signing key stolen                                | Self-revocation (`notcho keys revoke`) or staff revocation. Rotation to a new key                                                                                                                                                                                                      |
| Marketplace countersigning key stolen                       | The key stays in a KMS or HSM and can't be exported. The signer signs only approved versions, and every signature is logged. Hosts ship a second marketplace key, held offline, so the first can be retired by a host update. The key's self-revocation is pre-made and stored offline |
| Typosquatting, impersonation, fake "official" listings      | Name similarity checks at listing creation. Reserved names (`notcho`, platform names). The verified domain badge. Impersonation reports                                                                                                                                                |
| Malformed archives (zip bombs, path traversal, oversize)    | The §12.1 checks in `notcho_core::package`, run in an isolated worker with CPU, memory and time limits, before anything else reads the files                                                                                                                                           |
| Tampering with the CDN or the store                         | Packages are signed by the developer and countersigned. The feed and catalog name each package's `sha256`. Paths include the hash and are immutable                                                                                                                                    |
| Freeze or rollback (an old catalog or feed replayed)        | Feeds expire (ADR 0031). The catalog expires after 7 days (§5). The host's downgrade confirmation                                                                                                                                                                                      |
| Review bombing, fake ratings, spam accounts                 | Account age and a verified email. Burst detection. One rating per account. Report and moderation                                                                                                                                                                                       |
| False takedown notices (DMCA abuse against competitors)     | A counter-notice process. A delisting, not a revocation, until a person reviews it                                                                                                                                                                                                     |
| Remote behavior a static review can't see (fetched content) | The network permission names its hosts (§13.3). Reports. Version blocks and revocation                                                                                                                                                                                                 |
| Denial of service on the API                                | Reads served from the CDN. Rate limits. Uploads only with presigned, size-capped URLs                                                                                                                                                                                                  |
| Privacy leaks through telemetry                             | No user or device ids. IPs kept 30 days. Download counts only in aggregate                                                                                                                                                                                                             |

## Alternatives considered

- **Options A, B and D** above, with the reasons to prefer C.
- **No human review, automated only.** Cheaper and faster, but a 1.0 sandbox and a static scan don't catch a plugin that misuses permissions it was granted. Users read the marketplace's countersignature as "someone checked this".
- **The marketplace re-signs packages with its own key instead of countersigning.** It would break the pin: users' existing installs would refuse store updates, and the developer's identity would disappear. ADR 0031 chose countersigning for this reason.
- **The marketplace re-signs developer feeds.** Only the developer key can sign a feed (ADR 0031). The signed catalog (§5) gives the store its own freshness without that.
- **A single CDN path per version (`…/<version>.notchoplugin`).** Simpler, but a re-countersigned package would change bytes under the same URL, and caches would serve the old one.
- **GitHub Releases as the package store.** Free, but tied to each developer's repository. Nothing can be pulled centrally, and nothing passes review first.

## Consequences

- **NOT-476 (T-2502)** needs the owner's answers below before any build ticket starts.
- **An amendment to ADR 0031** (with NOT-480): the `notcho-catalog-v1` and `notcho-account-v1` prefixes, and version blocks in the revocation list. The core then verifies the signed catalog, and the host keeps a block list next to the revoked keys.
- **NOT-477 to NOT-484** build §2 to §9. The review worker, the signer and the CLI reuse `notcho_core`, so the backend is a new Rust crate or service in or beside this repository (open question 7).
- **The host** ships the marketplace public keys (two, §13) and the catalog and revocation URLs. The core gets a catalog client behind the network port.
- **Spec:** §2's planned table points here. §13.6 and §18 change when the amendment and `notcho publish` are built.

## Open questions for the owner

1. **Hosting:** option A, B, C (recommended) or D, and the region (EU, US or both)?
2. **Domain:** a subdomain of the docs site's domain (`market.notchonotcho.dev`) or a domain of its own? And does the website live inside the docs site (VitePress) or apart from it (NOT-481)?
3. **Legal entity and terms:** who operates the marketplace, the terms of service, the developer agreement, the privacy policy, a DMCA agent or EU DSA contact point (NOT-476)?
4. **The countersigning key:** cloud KMS or a hardware module, who holds the offline backup key, and is a second person needed to approve a revocation?
5. **Review policy:** must every version have a human review, or may clean updates be auto-approved after 3 releases? What turnaround is promised? Who reviews (the owner alone at first)?
6. **Unlisted and beta channels:** offer `beta` from the start? Allow unlisted (link-only) listings?
7. **Backend repository:** inside this monorepo (sharing the crates directly) or a separate private repository that depends on the published crates?
8. **Standalone apps:** host the builds and their Sparkle appcasts on the marketplace CDN, or only link to the developer's own downloads? The upload size cap (200 MB proposed)?
9. **Plugin ids:** first come, first served, with verified domains taking precedence (proposed), or require a verified domain for every id?
10. **Accounts:** which OAuth providers at launch (GitHub only for developers?), and are passkeys required for developers?
11. **Malware scanning budget:** ClamAV only, or a paid multi-engine scanner for app builds?
12. **Moderation and data retention:** accept the periods in §10 (IP logs 30 days, audit log 3 years, pulled uploads 1 year)?
13. **Paid listings (M26):** does the merchant of record also handle free accounts' sign-in, or does the marketplace's own auth stay the only one (affects §2)?

## Decisions (2026-12-27)

The owner chose the recommendations. Where a question had no single recommendation, the smallest choice that keeps the rest open was taken; the items still marked open don't block the code.

1. **Hosting:** option C (one Rust service, axum and sqlx, managed Postgres, R2 behind its CDN, a KMS). Region: open (deploy configuration only).
2. **Domain:** `market.notchonotcho.dev`. The website is its own app, served by the service, not part of the VitePress docs.
3. **Legal entity and terms:** open (NOT-476, the owner's).
4. **Countersigning key:** a cloud KMS key in a separate signer; who holds the offline backup key and second-person approval: open.
5. **Review:** every version gets a human review at launch; auto-approval can come later.
6. **Channels:** no beta channel and no unlisted listings at launch.
7. **Backend repository:** inside this monorepo, sharing the crates directly.
8. **Standalone apps:** builds and their appcasts are hosted on the marketplace CDN; uploads are capped at 200 MB.
9. **Plugin ids:** first come, first served, verified domains taking precedence.
10. **Accounts:** email magic links and GitHub at launch (Apple and Google later); developers need a passkey or TOTP to publish.
11. **Malware scanning:** ClamAV only.
12. **Retention:** the periods in §10.
13. **Sign-in for buyers:** the marketplace's own accounts only (ADR 0033).
