# 0033. Payments and licensing

- **Status:** Accepted (the owner chose the recommendations on 2026-12-27; see Decisions)
- **Date:** 2026-12-27
- **Ticket:** NOT-485 (T-2601); leads to NOT-486 to NOT-490 (M26)

## Context

[ADR 0032](0032-marketplace-architecture.md) (Proposed) designs the marketplace: one catalog for shared plugins and standalone apps, developer-signed packages countersigned by the marketplace, a signed catalog and revocation list, and a Rust backend that reuses `notcho_core`. It leaves paid listings to M26. This ADR proposes how they work: who takes the money, how a purchase becomes a license, and how a host checks one.

What is already built or decided, and has to keep working:

- **Signing** ([ADR 0031](0031-signed-plugin-packages.md), spec §13.6). Ed25519, keys written `ed25519:` and base64url, statements in RFC 8785 canonical JSON, and a distinct prefix per purpose (`notcho-package-v1`, `notcho-marketplace-v1`, `notcho-rotate-v1`, `notcho-revoke-v1`, `notcho-feed-v1`; ADR 0032 adds `notcho-catalog-v1` and `notcho-account-v1`). Signatures are checked strictly.
- **The core holds the logic** (spec §3). Packages, signatures, trust, feeds and update checks are in `notcho_core`, behind ports; hosts render and forward. The core reaches the network only through its filtering `HttpClient`.
- **No accounts on the user's machine.** spec §2 lists accounts and sync as not planned for the app, and ADR 0032 lets users browse, install and update without one, sending no user or device id (`User-Agent: notcho/<version> (<os>)` only).
- **Standalone apps** embed the full runtime and hand their plugin to the session's host (ADR 0030, spec §5.4). The guest's plugin is checked like an install, and the host runs it while the guest is connected.
- **Tickets.** NOT-486 (business setup, the owner's), NOT-487 (checkout and purchases), NOT-488 (licenses in the host), NOT-489 (developer payouts and dashboard), NOT-490 (refunds and revoked licenses).

The owner decides the business matters: the company, the vendor, the fees and the terms (NOT-486). So this ADR presents options and recommends one, but settles nothing. **Every price, fee and vendor capability below is an estimate from memory, not checked against the vendors' current terms. Verify each one before choosing.**

## Decision (proposed)

### 1. Who sells: merchant of record or own payment processing

Selling software to consumers in many countries means collecting and filing VAT, GST and US sales tax wherever the buyer is, handling chargebacks and fraud, and issuing compliant invoices. The options differ in who carries that.

| Option                                                        | Who is the seller                                                             | Tax and VAT                                                                                                | Fees (estimates, verify)                                                      | Strengths                                                                                 | Weaknesses                                                                                                                                                            |
| ------------------------------------------------------------- | ----------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **A. Merchant of record, one account (recommended)**          | The merchant of record (Paddle, Lemon Squeezy, FastSpring or similar) resells | The merchant of record registers, collects, files and remits worldwide                                     | ~5% + $0.50 per sale, often higher for subscriptions or payouts abroad        | No tax registrations for the operator. Chargebacks, invoices and fraud screening included | The operator then pays developers itself (§6). Vendor approval of a marketplace use case is not guaranteed. Payout timing is the vendor's                             |
| B. Merchant of record per developer                           | Each developer's own merchant-of-record account                               | Each developer's vendor handles it                                                                         | The vendor's fee; the marketplace fee invoiced separately or by revenue split | The operator never holds developers' money. Developers keep their vendor relationship     | Every developer must open and be approved for an account. Licenses arrive through many vendors' webhooks. Inconsistent checkout and refunds. Fee collection is manual |
| C. Own processing (Stripe with a tax add-on, or similar)      | The operator                                                                  | The operator registers for VAT (EU one-stop shop, UK), and US states once past their thresholds, and files | ~2.9% + $0.30 plus ~0.5% for tax calculation, plus filing services or staff   | Lowest fees. Full control of checkout                                                     | The operator carries every registration, filing, chargeback and invoice. Too much for a small team                                                                    |
| D. Connected-accounts marketplace (Stripe Connect or similar) | Each developer, with the operator as platform                                 | Each developer, unless the platform takes it on                                                            | Processing plus a platform fee                                                | Splits and payouts built in. Per-developer identity checks done by the vendor             | Tax stays with developers (most small developers can't file VAT worldwide), or moves back to the operator. The most integration work                                  |

**Recommended: A.** One merchant-of-record account for the marketplace operator, which lists every paid listing as its product and pays developers their share (§6). The reasons:

- **Tax is the largest hidden cost** of selling to consumers worldwide, and a merchant of record removes it for the operator and for every developer at once.
- **One checkout, one refund policy, one license source.** The license server (§3) listens to one vendor's webhooks.
- **Developers sign one agreement** (the developer agreement of NOT-476) and need no vendor account of their own.

The catch: paying many developers makes the operator a platform that reports sellers' income in some places (the EU's DAC7, US 1099-K-style forms; to verify with an accountant), and it holds developers' money between the vendor's payout and its own. Option B removes that, at the cost of every developer opening an account. Option D becomes better if volume grows enough that the fee difference outweighs the tax work, and a tax-filing service covers the rest.

Before choosing a vendor, the owner should confirm with each that it accepts a marketplace reselling third-party software (some merchants of record only sell the account holder's own products), and which countries it pays out to.

### 2. Pricing models

| Model            | How it works                                                                                                                                                                                                     | License (§3)                                                      |
| ---------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------- |
| **Free**         | As today                                                                                                                                                                                                         | None                                                              |
| **One-time**     | One price for the listing. It covers every version, or only versions within a range the developer sets (for example `1.x`), so a paid upgrade is a new purchase at a price the developer may discount for owners | Never expires. Optional `versions` range                          |
| **Subscription** | Monthly or yearly. Cancelling keeps it to the end of the period paid                                                                                                                                             | Expires at the period's end plus grace, renewed while paid        |
| **Free trial**   | For one-time or subscription listings: a fixed number of days (proposed 7 or 14, the developer chooses), once per account and listing                                                                            | A trial license that expires; the plugin then shows the buy state |

- **Prices** are set in US dollars by the developer from a list of price points (proposed: $0.99 steps up to $9.99, then $1 or $5 steps), and the merchant of record shows local prices and taxes. A minimum price (proposed $1.99) keeps the per-sale fixed fee from eating small sales.
- **Not proposed for M26:** in-plugin purchases (consumables, feature unlocks bought from inside the plugin), usage-based pricing, family sharing, bundles, coupons beyond what the vendor offers, and pay-what-you-want. Each needs SDK and protocol work; a later ADR can add them.
- **A listing's model can change** only forward: free to paid keeps everyone who installed it free (their install continues, see §4's grandfathering), and one-time to subscription keeps every one-time license valid.

### 3. From purchase to license

1. **Checkout** (NOT-487). The user signs in to the marketplace (ADR 0032 §2) and buys on the website or from the in-app store, which opens the vendor's checkout in the browser (the app takes no card details). The marketplace passes its own order reference to the vendor.
2. **The vendor's webhook** (signed by the vendor; the server checks it, and treats it as idempotent by event id) tells the license server about the payment, renewal, cancellation, refund or chargeback. The server records an **entitlement**: account, listing, model, versions, and for subscriptions the period end.
3. **Activation.** The host asks for a license for a device (§4). The server checks the entitlement and the activation limit, then signs a **license token**.

**The license token** is JSON, at most 4 KB, like `notcho.sig`:

```json
{
  "v": 1,
  "license": {
    "id": "lic_6f1c…",
    "plugin": "com.example.weather",
    "kind": "purchase",
    "versions": "1.x",
    "device": "ed25519:9qPz…",
    "issued": 1798761600,
    "expires": 1801353600,
    "refresh": 1799366400
  },
  "key": "ed25519:Lk3d…",
  "signature": "<base64url>"
}
```

- **Signed like everything else.** `signature` is `key`'s over a new prefix `notcho-license-v1\n` and `license` in RFC 8785 canonical JSON, checked with `verify_strict`. A license signature can't be replayed as any other kind.
- **A separate license key.** `key` must be one of the marketplace's license keys, which hosts ship beside the countersigning keys (two, one held offline, as ADR 0032 §13 proposes for countersigning). It isn't the countersigning key, so a leak of one doesn't forge the other, and it can live in the same KMS.
- **`kind`** is `purchase`, `subscription` or `trial`. **`versions`** (optional) is an npm range; a version outside it shows the buy state for the upgrade while the user may keep the version they have (§4). **`expires`** is required for subscriptions and trials and absent for purchases. **`refresh`** is when the host should next ask the server (§4).
- **Bound to a device, not to hardware.** `device` is the public half of a **device key**: an Ed25519 key pair each notcho app makes once and keeps in the OS keychain, as the CLI keeps signing keys. It identifies nothing about the person or the machine, and resetting it is the same as a new device. The token works only with that key, so copying the token to another machine doesn't move the license.
- **Bound to the account on the server only.** The token carries no email, name or account id. `id` is random, so the server can map it to the account and the host learns nothing.
- **Activation limit:** proposed 5 devices per license, managed from the account page (deactivating one frees a slot; the deactivated device's token stops at its next refresh). Each notcho app on a machine has its own device key (a standalone app can't share a keychain item with notcho.app), so a machine running both counts twice; the limit is set with that in mind.

### 4. How a host checks a license

The check is in the core (`notcho_core::license`, new), like `trust` and `feed`: a pure function plus a small manager, behind ports, testable with fakes.

- **What is paid.** The catalog (ADR 0032 §5) marks a listing's model and price, and the plugin's manifest gets an optional top-level `license: { marketplace }` field, naming the marketplace whose license the plugin needs. The manifest is inside the files the developer signs, so removing the field breaks the signature (the package then installs only as unsigned, with its warning, and its pin refuses it as an update). Paid packages must also set `engines.notcho` to a version that checks licenses: an older host treats the field as unknown and only warns (§12.2), and the marketplace's review refuses a paid package without that range.
- **When.** Before running a plugin whose manifest names a license: at launch, at install, when a guest hands it over, and when a token changes. `check(token, plugin, version, device, now, keys, revoked) → Valid { until } | Trial { until } | Expired | Missing | Revoked | WrongDevice | OutOfRange` is pure. A plugin without a valid license doesn't load its `index.js`; the host shows its slot's **buy state** (below).
- **No phoning home at launch.** Launching checks the stored token offline. The network is used only:
  - when `refresh` has passed, at most once a day, in the background, retried with backoff; and
  - by the signed revocation list that hosts already fetch daily with the catalog (ADR 0032 §5), which gains license revocations (§5). That fetch is anonymous and CDN-cached.
- **Refresh.** `POST /v1/licenses/refresh` with the token ids and a signature by the device key over `notcho-device-v1\n` and `{ licenses, nonce, time }` (another prefix). The answer is fresh tokens, or a reason one ended (refunded, cancelled, deactivated). It sends no account id: the device key and the token ids are enough. Proposed `refresh` periods: purchases 30 days, subscriptions 3 days before the period ends, trials never (they just expire).
- **Offline grace.** A one-time purchase never stops for being offline; only a revocation, which needs the network to arrive, stops it. A subscription's `expires` is the period's end plus a grace (proposed 14 days), so a user offline at renewal keeps working while the host retries. A trial ends at its `expires`.
- **Clocks.** The core keeps the latest wall-clock time it has seen (in the registry, beside the pins) and checks expiry against the later of that and the clock, so winding the clock back doesn't extend a trial. A clock wound forward and back only shortens grace once.
- **States the user sees** (NOT-488): `Trial` (days left, a Buy button), `Licensed`, `Grace` (renewal pending, a notice), and the buy state when `Missing`, `Expired`, `OutOfRange` or `Revoked`: the plugin's slot shows its name, the reason and **Buy…** and **Restore Purchase…** (which opens sign-in in the browser and activates this device). Settings lists each paid plugin's state. A plugin that stops mid-session (a revocation arrives) is unloaded with a notice, as a revoked key's plugins are today.
- **Restoring.** Sign-in happens in the browser. The app gets the tokens through a one-time code it polls for (as RFC 8628's device flow does in ADR 0032 §2) or a `notcho://` callback; it keeps no session, only the tokens, in the registry next to the plugin's entry.
- **Grandfathering.** A plugin installed while its listing was free keeps running without a license on that device: the versions published while it was free carry no `license` field, so they never need a token. The developer can choose to make only new major versions paid. (Amended 2026-12-28, NOT-545: the registry records no free install, and a paid version needs a token on every device; see Free-to-paid cutover below.)
- **Standalone apps** (ADR 0030) run the same core, so the same check runs in single-app mode: the app's own device key, tokens and buy state, with **Buy…** opening the listing's page. When a standalone app is a guest, it checks its license before handing its plugin over, and `handoff.register` gains an optional `license` (the token): the host checks its signature, plugin, version and revocation, and its `device` against the key the guest proves (since NOT-543, Hardening licenses below), and shows its state. A standalone app sold outside the marketplace may use its developer's own licensing; it then declares no `license` field and this ADR doesn't apply.
- **Developer Mode** (spec §13.4) skips the check for a plugin loaded from the developer's own connection, so developers can test paid plugins; a package installed normally is always checked.

This is not DRM that a determined user can't remove: the code is JavaScript in a package anyone who bought it can read. The aim is that honest users never meet friction and that casual copying (sharing a package or a token) doesn't work.

### 5. Refunds and revoked licenses

- **Refunds** go through the merchant of record (its policy, proposed 14 days no questions asked, which also satisfies EU withdrawal rules for digital content once the user is told; verify). The webhook ends the entitlement, and the license server adds the token ids to the license revocation list.
- **The license revocation list** is part of `/v1/revocations` (ADR 0032 §5): entries `{ license, reason }` signed by a license key over `notcho-license-revoke-v1\n`. Hosts get it with the daily fetch, so a refund stops the plugin within about a day once the device is online, with a notice that says why (NOT-490). Ids are random, so the public list reveals nothing about who bought what. Entries for licenses that would have expired anyway are dropped after that date.
- **Chargebacks** revoke like refunds, and the account can't buy again until the dispute is closed.
- **Cancelled subscriptions** aren't revoked; they lapse at the period's end.
- **Listing removed** (ADR 0032 §9): delisting or pulling a version doesn't revoke licenses, so buyers keep what they paid for. A version block or a key revocation for malware stops the plugin as it does today; the operator then offers refunds.
- **Developer leaves the marketplace:** existing licenses stay valid (the operator keeps the license server running for them), and the listing stops selling.

### 6. Developer payouts, fees and dashboards

- **Fee:** proposed **15% of the net price** (after tax and the merchant of record's fee), so the developer gets about 80% of the price before tax on a typical sale. Comparable stores take 15% to 30%. A lower first-year or first-$X rate is an option.
- **Payouts** (NOT-489): monthly, 30 days after the month ends (covering the refund window), above a minimum balance (proposed $50), by bank transfer through a payout service (Wise, Stripe Connect payouts, PayPal or similar; verify country coverage). Developers give tax details (W-9 or W-8BEN, or the EU equivalent) before their first payout. Refunds after a payout are netted against the next one.
- **Dashboard:** sales, refunds, trials started and converted, active subscriptions, churn, revenue per country, and payout statements, from the operator's own records of the webhooks (not the vendor's dashboard, which developers can't see under option A). The same aggregates as ADR 0032 §10: no buyer's identity is shown to the developer, only counts and amounts. A CSV export for their accounts.
- **Ledger:** every sale, refund, fee, payout and adjustment is an append-only ledger row in Postgres, reconciled monthly against the vendor's payout report. No balance is stored without its rows.

### 7. Fraud and abuse

| Threat                                                  | Mitigation                                                                                                                                    |
| ------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------- |
| Stolen cards, card testing                              | The merchant of record's screening. Rate limits on checkout per account and IP                                                                |
| Buy, keep, refund                                       | Refund revokes the license. Repeated refunds by one account flag it for review                                                                |
| Sharing a token                                         | The token needs the device key. The activation limit. Many activations from one license flag it                                               |
| Trial resets                                            | One trial per account and listing on the server. The clock high-water mark. A new device key still needs a signed-in account to start a trial |
| Copying the package and removing the `license` field    | Breaks the developer's signature; the package installs only as unsigned with a warning. Not preventable beyond that (§4)                      |
| Forged tokens                                           | Ed25519 with a key in a KMS. A leaked license key is replaced by the offline second key with a host update, as for countersigning             |
| Developer selling someone else's plugin or fake reviews | ADR 0032's review, verified domains and reports. Payouts held while an impersonation report is open                                           |
| Developer laundering money through own purchases        | Purchases of one's own listing don't count toward payouts or rankings. Unusual patterns hold the payout for review                            |

### 8. Privacy

- The host sends nothing at launch. A refresh sends the device key's signature and token ids, never an account id; an IP is logged 30 days as in ADR 0032 §10.
- The server keeps: account, entitlements, license ids and their device keys, activations (device key, when it was activated and its last refresh, `refreshed_at`), and the ledger. The license's account sees its devices and removes one to free its slot (NOT-535). Payment data (cards, addresses) stays with the merchant of record; the operator keeps the vendor's order id, the country (for tax reports and the dashboard) and the amounts.
- Purchase and ledger records are kept as long as tax law requires (often 7 to 10 years; verify per country), longer than ADR 0032 §10's other periods. Deleting an account deletes its activations and anonymises its entitlements; ledger rows keep only the order id and amounts.
- Developers get aggregates, never buyers' emails, unless the buyer opts in (not proposed for M26).

### 9. What changes where

- **Protocol** (`notcho-protocol`): `handoff.register` gains an optional `license`; the plugin list and settings messages gain a license state per plugin; a `license.buy` and `license.restore` command from the host UI to the core. All additive.
- **Core:** `notcho_core::license` (token reading and the pure check, the clock high-water mark), the refresh client behind the `HttpClient`, the license revocation entries in the revocation fetch, tokens and grandfathering in the registry, the manifest's `license` field (§12.2), the device key behind a new `DeviceKeyPort` (keychain on macOS, the OS credential stores elsewhere; a fake in tests), and the gate before a plugin loads.
- **Hosts:** render the buy, trial and grace states in the slot and Settings, and implement `DeviceKeyPort`. The sign-in and checkout open in the browser through the existing `UrlOpener`.
- **CLI:** `notcho publish` sets the listing's price and trial from the listing metadata; `notcho validate` checks the `license` field and `engines.notcho`.
- **Backend** (ADR 0032's service): entitlements, the license server and its KMS key, the webhook endpoint, the ledger, payouts and the developer dashboard.
- **ADR 0031 amendment:** the `notcho-license-v1`, `notcho-license-revoke-v1` and `notcho-device-v1` prefixes, beside ADR 0032's.

## Alternatives considered

- **Options B, C and D** above, with the reasons to prefer A.
- **License keys typed by the user** (serial numbers checked by a server at every launch). Familiar, but a launch needs the network, and a pasted key is easy to share. Signed tokens check offline.
- **Online check at every launch.** Simplest to revoke, but the app would fail offline and would tell the server every time a user starts it.
- **Binding to a hardware id** (serial number, MAC address). Survives a reinstall, but is personal data, is hard to read inside the App Sandbox, and changes with repairs. A random device key in the keychain identifies nothing.
- **Encrypting paid packages per buyer.** The plugin's JavaScript has to be decrypted to run, so the key is on the machine anyway; it adds key management for little gain.
- **The Mac App Store's in-app purchases.** notcho.app isn't distributed through the Mac App Store, its plugins couldn't be sold there, and Windows and Linux would need another answer.
- **Licenses only in standalone apps** (each developer handles their own). Fragments the experience and leaves shared plugins unpaid.

## Consequences

- **NOT-486 (T-2602)** needs the owner's answers below, the vendor's approval and the payout setup before NOT-487 to NOT-490 start.
- **NOT-487** builds checkout, webhooks, entitlements and activation; **NOT-488** the core check, the device key port, the host states and the handoff field; **NOT-489** the ledger, payouts and dashboard; **NOT-490** refunds, the license revocation list and its notice.
- **An ADR 0031 amendment** adds the three prefixes; **spec §12.2** gains the manifest's `license` field, **§13.6** the license check, **§14** the protocol additions, and **§18** the CLI changes, each when built.
- The marketplace backend now holds money and tax records, so it needs the ledger's reconciliation and backups to be tested, not only configured.
- Paid plugins need a host version that checks licenses, so paid listings can open only after that version ships.

## Open questions for the owner

1. **Vendor:** merchant of record (option A, recommended), per-developer accounts (B), own processing (C) or connected accounts (D)? Which vendor, after it confirms it accepts a marketplace reselling other developers' software?
2. **Company and country:** which legal entity sells, and where it is registered (this decides the platform reporting duties, such as DAC7, and the payout service)?
3. **Fee:** 15% of net (proposed), another rate, or a lower rate for a developer's first earnings?
4. **Pricing models at launch:** one-time and subscription both, or one-time first? Trials for both? Allow paid upgrades through `versions` ranges?
5. **Price points and minimum price:** the proposed $1.99 minimum and the step list?
6. **Activation limit:** 5 devices per license (proposed), knowing a machine running notcho.app and a standalone app counts twice?
7. **Grace periods:** 14 days for subscriptions (proposed), and one-time purchases never stopping for being offline?
8. **Refund policy:** the vendor's default, or a fixed 14 days, and does a refund always revoke at once?
9. **Payouts:** monthly with a 30-day hold and a $50 minimum (proposed)? Which payout service and countries?
10. **Free-to-paid changes:** grandfather existing installs (proposed), or let the developer choose?
11. **Standalone apps sold outside the marketplace:** leave their licensing to the developer (proposed), or offer the license server to them as a service?
12. **Sign-in for buyers:** the marketplace's own accounts (ADR 0032 §2), or the vendor's customer portal as well (ADR 0032's open question 13)?
13. **Record retention:** the tax-law period for purchase records in the operator's country?

## Decisions (2026-12-27)

The owner chose the recommendations. Business items stay open and don't block the code.

1. **Vendor model:** a merchant of record (option A). Which vendor: open, after it confirms it accepts a marketplace reselling other developers' software.
2. **Company and country:** open (NOT-486).
3. **Fee:** 15% of net.
4. **Pricing models:** one-time and subscription, a trial once per account for both, paid upgrades through `versions` ranges.
5. **Prices:** the proposed steps and the $1.99 minimum.
6. **Activations:** 5 devices per license.
7. **Grace:** 14 days for subscriptions; one-time purchases never stop for being offline.
8. **Refunds:** the vendor's default policy; a refund revokes the license at once on the server, and hosts stop it within about a day.
9. **Payouts:** monthly, a 30-day hold, a $50 minimum; the payout service and countries: open.
10. **Free to paid:** existing installs are grandfathered.
11. **Standalone apps sold elsewhere:** their licensing is the developer's.
12. **Buyer sign-in:** the marketplace's own accounts.
13. **Record retention:** open (the operator's tax law).

## Implementation (NOT-487)

The marketplace service's `payments` module (spec §5.5) builds checkout, purchases and licenses on these decisions:

- **Price points:** US cents, $1.99 to $49.99 every dollar ending in .99 (`199`, `299`, … `4999`), then every $5 from $54.99 to $999.99 (`5499`, `5999`, … `99999`). Free is 0.
- **Trials:** 7 or 14 days, on paid listings only, once per account and listing even after the trial ended (a unique index).
- **Model changes:** free to paid and one-time to subscription; going paid records the cutover (time and latest published version) once.
- **Already owned:** checkout refuses a live non-trial license whose `versions` equal what the listing sells now, so a new range is a paid upgrade.
- **Tokens:** ids are `lic_` and 32 random hex digits, orders `ord_` likewise. Purchases refresh 30 days after issue; subscriptions expire at the period end plus `GRACE` and refresh 3 days before the period end (or now); trials expire at their end and never refresh.
- **Refresh requests:** within 5 minutes of the server's clock either way, a nonce once per device key, nonces kept 10 minutes, at most 100 ids. The answer is `{ tokens, ended: [{ license, reason }] }`, reasons `not_activated` (also an unknown id, so ids aren't probed), `revoked` and `expired`.
- **Webhook idempotency:** by the vendor's event id, recorded only after the event is handled, so a failed one is retried; a second payment of an order keeps its license (one license per order) and a renewal never moves the period end back.
- **No vendor yet:** `adapters::NoVendor` refuses checkout and webhooks until the owner picks the merchant of record; its adapter then implements the `PaymentVendor` port.
- **License key:** `MARKET_LICENSE_KEY`, a 32-byte seed file like `MARKET_SIGNING_KEY`, until the KMS adapter.

## Hardening (NOT-535)

- **Activation limit under concurrency:** the Postgres store counts and inserts in one transaction after `SELECT … FOR UPDATE` on the license's row, so activations of one license take turns and each count sees the ones committed before it (READ COMMITTED). A row lock rather than SERIALIZABLE: no serialization failures to retry. The in-memory fake holds one lock over both. A store-contract test races 20 activations against both stores.
- **Checkout rate limits:** through the `Limiter` port, 30 an hour per connecting IP (counted first, as for sign-in links) and 10 an hour per account (§7, card testing).
- **Who may buy:** checkout and trials refuse the listing's own account (409 `own_listing`) and a delisted listing (404, as its other public reads).
- **Deactivation:** `DELETE /v1/licenses/{id}/devices/{device}` by the license's account frees a slot. 5 deactivations per license in 30 days, since each freed slot takes a new token and a purchase's token never expires; the deactivated device's refresh answers `not_activated`. Activations record `refreshed_at`, the last refresh, shown with the devices when restoring purchases.
- **Not built here:** the website's buy, trial and restore pages; the real `PaymentVendor` adapter (NOT-486); `MARKET_LICENSE_KEY` moving to a KMS.

## Hosts (NOT-488, NOT-490's host side, 2026-12-28)

Every host composes its core in the FFI's root, so macOS, Windows and Linux share this:

- **Device key:** made once from the OS's random bytes and kept in the data directory (`device.json`, `license::device_key`), not the OS keychain §9 names: the hosts have no keychain port yet, and a file keeps tests off the user's keychain. A key that doesn't read is made again; tokens bound to the lost one show the buy state until restored. A key that can't be saved is logged and no paid plugin runs. Moving it to the keychain is a later change.
- **Refresh:** with each daily update check (a minute after launch, then every 24 hours; a guest app too since NOT-537), one `POST <market>/v1/licenses/refresh` carries every stored token whose `refresh` time has come; trials never refresh. The daily check is the retry: no separate backoff. A fresh token replaces the stored one unless it doesn't verify for that plugin; a license in `ended` loses its token whatever the reason, so a deactivated device's never-expiring purchase stops (`not_activated`), and a running plugin stops with a notice saying why (revoked, expired, or this device no longer activated). An answer that doesn't arrive or read is logged and the tokens kept: a purchase never stops for being offline, and a subscription's `expires` already holds its grace.
- **Mid-session expiry:** the daily check also checks each running paid plugin's license again, so a trial or subscription that ends while it runs stops within a day.
- **Buy and restore:** Settings shows a trial's days left, and for the buy state **Buy…** (`<market>/buy/<id>?device=<device key>` since NOT-540, before it `<market>/listings/<id>`) and **Restore Purchase…** (`<market>/restore/<id>?device=<device key>`), opened in the browser. The restore page and handing its token back to the host: see Delivering tokens (NOT-537) and Buying for a device (NOT-540).
- **License keys:** `license::LICENSE_KEYS`, empty until the marketplace's license key exists, as `MARKETPLACE_KEYS` is.

## Delivering tokens (NOT-537, 2026-12-28)

§4's "Restoring" left open how a token reaches the host. Neither a deep link nor a one-time code: the host already signs requests with its device key, so it claims its tokens the way it refreshes them.

- **The restore page** (`/restore/<listing>?device=<device key>`, a website page behind the session cookie, its form checked for the site's `Origin`) lists the signed-in account's live licenses of the listing and activates the device for the one chosen (`Payments::activate`: ownership, a live license, the 5-device limit). It shows no token: nothing to copy or leak from the browser.
- **Claiming** extends the refresh rather than adding an endpoint: `RefreshRequest` gains `plugins`, the paid plugins the host has no running license for (at most 100). The server answers a token for each, from a live license activated on the request's device key, a purchase or a subscription before a trial, one per plugin. It needs no account and leaks nothing: only the device key's holder signs the request, only licenses activated on that key count, and nothing is said about a plugin without one (no `ended` entry), so a request can't enumerate who bought what. Replay is the refresh's guard: the signature covers `plugins`, the time is within 5 minutes and each nonce is used once per device key. The activation limit holds because only the page activates.
- **When the host claims:** with each daily check, and after the user opens **Buy…** or **Restore Purchase…**, every 30 seconds for ten minutes or until no paid plugin lacks a running license. Polling is how §4 meant the device flow to work; it needs no `notcho://` scheme on three platforms nor focus events in three hosts. Since NOT-540 the buy page activates the device itself, so Buy… completes alone (Buying for a device, below).
- **Guest apps:** the token belongs to the guest app's device key, so the guest refreshes and claims its own tokens even while the host runs its plugin, and hands its token over: `handoff.register` and `handoff.grants` carry an optional `license`, sent again whenever the guest's token changes. The host checks it against the guest's proven device key (since NOT-543; Hardening licenses, below); its daily check and the revocation list stop the guest's plugin as they do its own. Since NOT-540 the host's Buy… and Restore Purchase… for a guest's plugin have the guest open the pages (Buying for a device, below).

## Buying for a device (NOT-540, 2026-12-28)

What NOT-537 left open:

- **Buy… activates the device.** The host opens `/buy/<listing>?device=<device key>`, a website page behind the session that shows the price and checks out for that key. The order keeps the key (`orders.device`, migration 0017) and the vendor's payment event activates it on the new license through the store's activation limit, so the host's poll claims the token without Restore Purchase…. The key travels in our own order, not the vendor's metadata: only our database says which device a payment activates. A second payment event of an order whose license is at its 5 devices activates nothing; the buyer frees a slot and restores.
- **Signing in comes back.** A signed-in page reached without a session keeps its path in a `__Host-back` cookie (15 minutes, a sign-in link's life) and signing in, by an emailed link opened in that browser or by GitHub, goes back there. A cookie, not a `next` parameter or the OAuth `state`: the state is the accounts module's, kept server-side, and a parameter would let any link choose where signing in lands; the cookie is set only by the site's own redirect, travels the GitHub round trip beside the state's cookie, and is read only as a same-site path (`/`, not `//`, plain URL characters only, at most 512 bytes): no absolute URL, `//host`, backslash or percent-encoding.
- **A guest app's plugin:** the host's Buy… and Restore Purchase… send the guest `handoff.license { plugin, restore }`, and the guest app opens the page with its own device key and polls, as its own Settings does. The simplest secure way of the two: the other, the guest sending its public key for the host to open the pages with, would still leave the claim to the guest's next daily check, since only the key's holder can sign it; asking the guest moves no key and needs no new trust (the channel already proves its token, and a guest's core opens only its installed paid plugin's page). The host neither opens a page nor polls for a guest's plugin.
- **Devices on the website:** `/account/licenses` lists each license's devices (key, activation, last refresh) with a form that deactivates one through `Payments::deactivate`, so its 5-a-month limit holds; the restore page links to it, where the device-limit error sends the buyer.
- **Refresh rate limit:** 60 refreshes an hour per device key through the shared `Limiter`, counted once a request verifies and passes the time and nonce checks, so nobody can use up another device's count with requests they can't sign. A day's check and the polls after two Buy… or Restore Purchase… (20 each) fit; past it the host logs the refusal and keeps its tokens.

## Refunds and chargebacks (NOT-490)

- **A refund revokes at once** on the server, and reaches hosts within about a day: at their next daily revocation fetch, or a refresh that comes first, which answers `revoked`. Full or partial (Decisions 8 makes no exception; the operator decides a partial refund with the vendor, knowing it ends the license). A chargeback revokes the same way and marks its order disputed; the account's checkouts are refused (409 `disputed`) until the vendor reports the dispute closed. Trials stay open to it.
- **The revocation is signed when it is made,** by the license key through the `Signer` port, and kept with the license, so serving the list signs nothing and a KMS is called once per revocation. A signer that is down fails the webhook, which isn't recorded, so the vendor's retry revokes.
- **The list drops an entry** once its license's tokens would have expired anyway (a trial's end; a subscription's period end plus `GRACE`); a purchase's entry stays for good, among the newest 10,000 (NOT-545, below).
- **Activations stay** with a revoked license, so its devices' refreshes answer `revoked` rather than `not_activated`, and restoring purchases lists it with `revoked: { at, reason }`.
- **Out of order:** a refund or chargeback for an order without a license yet is 404 and not recorded; the vendor retries it after the payment event.

## Subscriptions after refunds and disputes (NOT-544)

- **Revoking a subscription cancels it** through `PaymentVendor::cancel`, so it doesn't renew on a revoked license or bill a buyer who subscribes again. The cancel runs after the revocation and the ledger entry: one that fails leaves both and fails the webhook, which isn't recorded, so the vendor's retry cancels again (the adapter treats a cancelled subscription as cancelled). A `renewed` event of a revoked subscription anyway is no sale: it cancels again and is recorded as `renewed_revoked`, for the operator to refund, and mailed to the reviewers' address (`MARKET_REVIEWERS`) with the order and event id (NOT-546): a mail is the smallest thing the operator sees; an admin list waits for more such events.
- **A dispute's closing says who won.** Lost, the license stays revoked. Won, the vendor's money back is booked as an `adjustment` (the ledger stays append-only) and the order gets a new license rather than its revocation lifted, since hosts keep a revoked id for good. It keeps the order, kind, versions and period end and is activated on the old one's devices, so their claim picks it up. An order has one live license, so a second closing or payment event makes none. The adjustment is booked after the copy, so a copy that fails midway fails the webhook and the vendor's retry finishes it onto the license already made (NOT-546).
- **A closed dispute stays closed:** a later chargeback event of the order revokes as any chargeback does but doesn't hold the account's checkouts again.
- **A double submit pays once:** checkout reuses the account's unpaid order of the listing from the last day (a vendor checkout's life) at the same price and for the same device, and the vendor opens the same checkout for the same order. A subscription in its grace no longer counts as owned: it renews no more, so it sells again.
- **Only a subscription renews:** a `renewed` event of a one-time purchase is 404 and changes nothing.

## Ledger, sales and payouts (NOT-489)

- **The ledger** books the vendor's own amounts: each webhook carries `net`, the cents after tax and the vendor's fee, so the marketplace never computes tax. The fee (Decisions 3) is 15% of it, rounded half away from zero, refunds negative with their fee given back. One row per order payment (`paid:<order>`), per dispute (`chargeback:<order>:<n>` and `dispute_closed:<order>:<n>`, `n` its won disputes before: NOT-546) and per other event (`<kind>:<event id>`), so retries, a second payment event and a dispute's other chargeback events book once and partial refunds add up. A dispute's state comes from the ledger itself, so no table changes: a chargeback books while the order's chargebacks equal its wins, a win while they exceed them. Append-only in Postgres.
- **Statements** follow Decisions 9 per calendar month (UTC): due 30 days after the month ends, or once the vendor's payout covering it arrives if later (the `PaymentVendor` port gives the schedule); below $50, or negative after refunds, the balance carries over, which nets refunds after a payout against the next one.
- **The dashboard** is a website page, `/account/sales`, with counts and amounts only (§6); revenue by country, churn, trial conversion and the CSV export wait for the vendor, which knows the country.
- **Not built here:** recording payouts made and the developers' tax details, which need the payout service (Decisions 9, open); holding payouts for open reports or unusual patterns (§7).

## Host licenses: trials, clocks, long lists and the cutover (NOT-545, 2026-12-28)

- **Paying during a trial.** A plugin running on a trial still claims a token with the daily check and the Buy… poll, so a purchase or subscription made during the trial replaces it with the next claim; the server answers the paid license before the trial. A claimed token that doesn't run (a purchase of other versions) never replaces a running trial.
- **A clock that jumped ahead.** Refresh requests carry the wall clock, not the latest time seen, so the server's 5-minute window accepts them. A fresh token that verifies bounds the time seen: seen more than a day past the token's `issued` drops to the wall clock, or to `issued` if later. `issued` is signed by the marketplace, so this never drops the time below the marketplace's clock and extends no trial; within a day, a clock a little fast keeps its time.
- **Long revocation lists.** The list carries the newest 10,000 license revocations at most (about 2 MB of the hosts' 4 MB), so refunds never crowd out blocks and key revocations; a host that missed an older one stops its tokens at their next refresh. Hosts keep a list's license revocations with one registry save.
- **Free-to-paid cutover.** Not built on hosts, on purpose: free versions carry no `license`, so they run without a token everywhere, which is the grandfathering that holds. Running a paid version free on a device that installed it free would need a record the host trusts; the registry is a file the user can edit, so a local record would let anyone run paid versions free, and the marketplace signs no per-device grant. The cutover the server records (`{ at, version }`) stays for the developer and support. The update to the first paid version is offered as any update, and declining it keeps the free one. Its permission prompt says so (NOT-547): the core marks an update `paid` when the new manifest names a `license` and the installed one doesn't, and every host adds that the new version needs a license to run and that cancelling keeps the free version. No update applies without the prompt (feeds included), so there is no automatic update to hold back; the prompt asks for no extra acknowledgement, as a downgrade's does, since declining loses nothing: the free version stays, feeds offer only versions newer than the declined one (`declined`), and the store's Update still installs it when the user chooses.

## Hardening licenses (NOT-543, 2026-12-28)

A review of NOT-537 and NOT-540 found five gaps, each closed with the smallest change:

- **A guest's token is bound to the guest's device.** The host checked a guest app's token without its `device`, so a token copied to any machine ran through a guest app there. The host's `hello` now carries a fresh nonce, and `handoff.register` carries `device`: the guest's device key and its signature over `notcho-handoff-device-v1\n` and that nonce. The host's server keeps the key only when the signature verifies for that connection's nonce, so a proof can't be replayed from another connection, and the core checks the guest's token against it. A guest that proves none, an older app, runs no paid plugin on the host (the old check let any token through, which compatibility can't keep). The guest also sends its token only while its own check lets it run.
- **Only a session buys and manages licenses.** Checkout, trials, the license list, activation and deactivation refused nothing but a missing token, so a CI `publish:<plugin>` token could buy, activate and deactivate. They take a session only (403 `forbidden`), as the account's other pages do.
- **The buy and restore pages show the device.** Both take the device key from the link, so a crafted link could activate the sender's device on the buyer's license. A page signed by the device (a short-lived request the app signs) would stop that outright but needs a new endpoint and a signed URL on three hosts; showing the key's fingerprint (`PublicKey::fingerprint`, the first 8 bytes of its SHA-256 in hex, as keys show elsewhere) on both pages, and the same fingerprint in notcho's Settings beside each paid plugin's license (a guest's plugin shows the key its app proved), lets the buyer see the device before acting. 64 bits are too many to grind a lookalike key for.
- **Per-IP limits count an IPv6 client by its /64**, which one host or home is given whole; counting each address let one client use its whole /64.
- **Rate limits slide.** Fixed windows from 1970 let twice a limit through across a window's end, which for device deactivations (each frees a slot for a new token) doubled the 5 a month. The `Limiter` keeps its shape (`hit(key, limit, window)`) but counts a hit unless `limit` were counted in the last `window` seconds, keeping the counted hits' times (`rate_limits.hits`, migration 0019; the counts kept so far start over), and a refused hit isn't counted. Deactivation counts only a device activated on the license: a request for another is 404 before the count.
