# The manifest: `notcho.json`

Every plugin has a `notcho.json` at the root of its project. It says who the plugin is, what it needs, and which notcho versions it runs on. The code says what the plugin draws; the manifest says what it may do. The design is in the [specification](../spec.md), §12.

## Example

```json
{
  "$schema": "https://notchonotcho.dev/schema/manifest-v1.json",
  "schemaVersion": 1,
  "id": "com.example.focus",
  "name": "Focus",
  "version": "1.0.0",
  "description": "A Pomodoro timer in your notch",
  "author": "Example",
  "category": "alert",
  "presentation": "on-demand",
  "engines": { "notcho": "^1.0.0" },
  "permissions": ["notch.alert", "storage"]
}
```

`$schema` gives your editor autocomplete and inline errors. The JSON Schema is generated from the Rust types the host validates with, so the two can't drift apart: [`manifest-v1.json`](https://notchonotchodotdev.github.io/notchofw/schema/manifest-v1.json). The site serves it at the `$schema` URL once it moves to the notchonotcho.dev domain; until then an editor that fetches the `$schema` URL finds nothing, and the copy above is the one to point a setting at.

## Fields

| Field              | Required | Rule                                                                                            |
| ------------------ | -------- | ----------------------------------------------------------------------------------------------- |
| `schemaVersion`    | yes      | `1`. Any other value is refused, naming the supported version.                                  |
| `id`               | yes      | Lowercase reverse-DNS, at least 3 segments, at most 128 characters. See [below](#id).           |
| `name`             | yes      | 1–40 characters. Shown in the install prompt and Settings.                                      |
| `version`          | yes      | [Semver](https://semver.org), e.g. `1.2.0`. Pre-releases (`1.2.0-beta.1`) are allowed.          |
| `category`         | yes      | `alert`, `media`, `progress`, `widget` or `ambient`. See [below](#category).                    |
| `presentation`     | yes      | `persistent` or `on-demand`. See [below](#presentation).                                        |
| `engines`          | yes      | `{ "notcho": "<range>" }`: the notcho versions the plugin runs on, in npm range syntax.         |
| `description`      | no       | A short description.                                                                            |
| `author`           | no       | Who made it. Shown in the install prompt.                                                       |
| `defaultLocale`    | no       | A language tag such as `en` or `pt-BR`: the catalog `t()` falls back to. Default: `en`.         |
| `localized`        | no       | `{ "fr": { "name": "…", "description": "…" } }`: the name and description in other languages.   |
| `permissions`      | no       | What the plugin may do. Default: nothing. See [Permissions](permissions.md).                    |
| `network`          | no       | `{ "hosts": [...] }`: the hosts `fetch` may reach. Required with the `network` permission.      |
| `keepPageOnUpdate` | no       | `false` closes the plugin's page when an update of it installs. Default: `true`, it stays open. |
| `updates`          | no       | The `https://` URL of your signed update feed. See [below](#updates). Default: none.            |
| `license`          | no       | `{ "marketplace": "..." }`: a paid plugin's marketplace. See [below](#license). Default: free.  |
| `app`              | no       | The standalone app built from the plugin. See [below](#app).                                    |
| `build`            | no       | Written by `notcho build` (`sdk`, `abi`). Don't write it yourself.                              |
| `$schema`          | no       | The schema URL, for editors.                                                                    |

An unknown top-level field is a warning, not an error. The install prompt and Settings show `localized`'s name for the first of the user's languages that has one (`fr-CA` reads `fr`), else `name`.

### `id`

- Matches `^[a-z0-9-]+(\.[a-z0-9-]+){2,}$`: lowercase letters, digits and dashes, in at least three dot-separated segments, such as `com.example.focus`.
- At most 128 characters.
- `dev.notchonotcho.` and `com.apple.` are reserved.
- The first segment can't be a name Windows reserves (`con`, `nul`, `com1`, …).

The id is the plugin's identity. A package with the same id as an installed plugin is an update of it.

### `category`

The category sets the plugin's default priority for the compact slots, when several plugins want them. The user's order in Settings comes first. [Presentation](presentation.md) explains how the notch is shared.

| Category   | Priority | For                                                     |
| ---------- | -------- | ------------------------------------------------------- |
| `alert`    | 90       | Things that need attention now. Requires `notch.alert`. |
| `media`    | 50       | Now playing, calls.                                     |
| `progress` | 40       | Timers, downloads, builds.                              |
| `widget`   | 20       | Glanceable information.                                 |
| `ambient`  | 10       | Background decoration.                                  |

### `presentation`

- `on-demand`: the plugin owns the compact slots only while it has called `notch.setActive(true)`. Most plugins want this.
- `persistent`: the plugin is always active.

### `keepPageOnUpdate`

When an update of your installed plugin installs while its page is open, the notch stays open on that page and the new version takes it over. Set `keepPageOnUpdate` to `false` to close the page instead, as if the plugin had stopped: the new version starts afresh. Hot reload and hot restart always keep the page.

### `updates`

The `https://` address of your plugin's update feed, which `notcho feed` writes and signs with your key. The app checks it a minute after it starts, then daily and when the user asks, and offers a newer version through the usual update prompt. See [Publishing](publishing.md#update-feeds).

### `license`

A paid plugin names the marketplace that sells it: `"license": { "marketplace": "market.notchonotcho.dev" }`. The app then runs it only with a valid license from that marketplace on this device: a purchase, a subscription (with 14 days' grace when a renewal is late), or a trial until it ends ([ADR 0033](adr/0033-payments-and-licensing.md)). Without one the plugin is installed but doesn't start. A plugin you load with `notcho dev` (Developer Mode) runs without a license, so you can test it. The field is covered by your signature, so removing it from a copy breaks the signature. Paid listings aren't open yet.

### `engines.notcho`

An npm range: `^1.0.0`, `>=1.0.0 <2.0.0`, `1.x`. It is checked when the plugin is installed **and** each time it loads, since the app may have been downgraded since. A pre-release notcho matches ranges that include pre-releases. It is read before the rest of the manifest: a plugin whose range leaves out this notcho is refused for that (`needs notcho ^1.4.0; this is notcho 1.0.0`) even when it also uses a category or permission this version doesn't know.

### `network.hosts`

Required, and not empty, when `permissions` has `network`. Each host is:

- A lowercase hostname with at least two labels: `api.example.com`.
- Or `*.` and a hostname: `*.example.com` matches `a.example.com` and `a.b.example.com`, but not `example.com`. List both if you need both.
- No IP addresses, ports, schemes or paths. International names in punycode (`xn--…`).

`network.hosts` without the `network` permission is a warning.

### `app`

The app `notcho build --app` makes from your plugin: your own signed app, with your name and icon, that runs the plugin in the notch without notcho installed. Standalone apps are planned for M23 (the hosting handoff and single-app mode are still to come); the section is in the 1.0 schema so your manifest won't need to change. `notcho build --app` already assembles `dist/<name>.app` from the plugin and the prebuilt host, signed ad hoc for local runs on a Mac, or with your Developer ID, notarized and in a DMG for others ([Standalone apps](standalone.md)); on Windows and Linux it makes the app unsigned, to sign on a Mac. Every field is optional, and each defaults from the plugin's:

```json
"app": {
  "name": "Focus Timer",
  "bundleId": "com.example.FocusTimer",
  "icon": "assets/app-icon.png",
  "version": "1.0.0",
  "copyright": "© 2026 Example Ltd",
  "category": "productivity",
  "minimumSystemVersion": "14.0",
  "updates": {
    "feedUrl": "https://example.com/focus-timer/appcast.xml",
    "publicKey": "J9Hb4hMebM/q1U9sSv22uRo2sfvDzOIi+QXQH9+th2U="
  }
}
```

- `name`: 1–40 characters. Default: `name`.
- `bundleId`: reverse-DNS, letters, digits and `-` in at least 2 dot-separated segments, at most 155 characters; `dev.notchonotcho.` and `com.apple.` are reserved, in any case. Default: `id`.
- `icon`: a square PNG of at least 1024 × 1024 px under `assets/`; `notcho validate` reads the file and checks its size. Default: notcho's placeholder icon.
- `version`: three whole numbers, such as `1.2.0` (macOS has no pre-releases). Default: `version` without its pre-release or build.
- `copyright`: any text, shown in About. Default: `Copyright © <author>`, when there's an author.
- `category`: the Mac App Store category, one of `business`, `developer-tools`, `education`, `entertainment`, `finance`, `games`, `graphics-design`, `healthcare-fitness`, `lifestyle`, `medical`, `music`, `news`, `photography`, `productivity`, `reference`, `social-networking`, `sports`, `travel`, `utilities`, `video` and `weather`. Default: `utilities`.
- `minimumSystemVersion`: the oldest macOS the app runs on, such as `14.0`; 14 or later, as notcho needs. Default: `14.0`.
- `updates`: where the app updates itself from, with [Sparkle](https://sparkle-project.org): `feedUrl`, the `https://` address of your update feed (`appcast.xml`), and `publicKey`, the EdDSA public key Sparkle's `generate_keys` prints (44 characters). Both are required. Default: none, so the app doesn't update itself. See [Updates](standalone.md#updates).

An unknown field in `app` is a warning. A [flavor](environments.md#flavors) can change the section: its `app` fields replace yours one by one, its `icon` sets `app.icon`, and its `idSuffix` is added to the `bundleId` you wrote, so a staging app installs beside the real one.

## Where it's checked

`notcho validate`, `notcho build` and `notcho pack` check the manifest and report every problem at once. The notcho app checks it again when the plugin is installed; it never trusts a package checked elsewhere.

## The package

`notcho pack` writes `<id>-<version>.notchoplugin`, a zip holding:

```text
notcho.json      the manifest, with the build section
index.js         the plugin, one ES module
index.js.map     optional; used only in developer mode
assets/          optional PNG, JPEG, GIF and WebP images, in subfolders if you like
locales/         optional message catalogs, one <language>.json each, such as en.json or pt-BR.json
notcho.sig       optional; your signature, when you have a signing key (notcho keys)
```

Anything else rejects the package. It must be at most 20 MB compressed, 50 MB uncompressed and 500 entries.
