# Publishing a plugin

When the plugin works in the simulator and its tests pass, you pack it into one file and share that file. This page covers packing, how people install it, and what happens when you ship an update. The design is in the [specification](../spec.md), §12 (package and manifest), §13 (security) and §18 (CLI).

## Pack it

In the plugin's folder:

```bash
bun run pack
```

```text
notcho pack: no problems found
notcho pack: wrote com.example.focus-1.0.0.notchoplugin (3 files)
```

`notcho pack` first runs `notcho build`: it type-checks, bundles `src/` into `dist/`, writes the `build` section into the manifest, and runs `notcho validate`. If any of that fails, nothing is packed. Then the notcho core's own package reader checks the package, as install will: if it refuses it, pack fails with the reason and writes nothing. Last, it writes `<id>-<version>.notchoplugin` in the project folder. If that file is already there, it is replaced, and pack says so.

### Sign it

When you have a signing key, pack signs the package with it, and the app can tell that an update comes from you ([ADR 0031](adr/0031-signed-plugin-packages.md)). Make a key once; it lives in your OS keychain:

```bash
bunx notcho keys new
```

```text
public key: ed25519:iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w
fingerprint: 3475 0f98 bd59 fcfc
```

From then on, pack adds `notcho.sig` and says who signed it:

```text
notcho pack: wrote com.example.focus-1.0.0.notchoplugin (4 files)
notcho pack: signed by 3475 0f98 bd59 fcfc (ed25519:iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w)
```

The app shows the key's fingerprint when someone installs the plugin, and pins it: from then on it installs an update of the plugin only when the update is signed with the same key, so nobody else can replace your plugin. An unsigned plugin's first signed update pins the key the same way. `notcho keys show` prints the key again. Keep a backup: a lost key can't sign updates for the plugins it signed. `notcho keys export <file>` writes the key encrypted with the passphrase in `NOTCHO_SIGNING_PASSPHRASE`:

```bash
read -rs NOTCHO_SIGNING_PASSPHRASE && export NOTCHO_SIGNING_PASSPHRASE
bunx notcho keys export notcho-key.json
```

To sign in CI, store that file's contents in the secret `NOTCHO_SIGNING_KEY` and the passphrase in `NOTCHO_SIGNING_PASSPHRASE`; pack uses them instead of the keychain. `notcho pack --sign` fails rather than write an unsigned package. On a new computer, `notcho keys import <file>` puts the backup into its keychain, with the passphrase in `NOTCHO_SIGNING_PASSPHRASE`.

If your key may have leaked, or you just want a new one, rotate it:

```sh
bunx notcho keys rotate
```

This makes a new key and has the old one sign it over, then forgets the old one. Every package and feed you sign from then on carries that hand-over, so the app installs your updates for users pinned to the old key, and moves their pin to the new one. Export the new key again (earlier backups hold the old key) and replace `NOTCHO_SIGNING_KEY` in CI. A key that leaked can still sign updates until users have taken one signed by the new key.

If a key leaked and you can't wait for that, revoke it, naming each update feed you serve:

```sh
bunx notcho keys revoke feed.json
```

This adds a revocation, signed by the key itself, to each feed; upload them again. Once the app reads one, it installs nothing that key signed, including your rotations from it, and Settings flags the plugins it signed with Uninstall…. A thief can't undo it. Users then reinstall your plugins signed with a new key: remove `notcho signing key` from the keychain and run `notcho keys new`.

### What's in the package

A `.notchoplugin` is a zip that holds:

```text
notcho.json      the manifest, with the build section
index.js         the plugin, one ES module
index.js.map     the source map; the app uses it only in developer mode
assets/          the images under your project's assets/, subfolders included
notcho.sig       your signature, when you have a key (see Sign it above)
```

Only PNG, JPEG, GIF and WebP images go in from `assets/`. Pack leaves out everything else with a warning, and still writes the package:

```text
assets/notes.txt: warning: not packed: assets/ holds PNG, JPEG, GIF and WebP images only
notcho pack: 0 errors, 1 warning
notcho pack: wrote com.example.focus-1.0.0.notchoplugin (3 files)
```

It leaves out other file types, symlinks, other files in `dist/`, and names the app would refuse: names with `\`, `:` or control characters, and names Windows can't create, such as `con.png`.

### Limits

The app refuses a package that breaks these rules, so pack checks them too. If one fails, pack stops with an error and writes nothing:

| Rule            | Limit                                                                                             |
| --------------- | ------------------------------------------------------------------------------------------------- |
| Packed size     | 20 MB                                                                                             |
| Unpacked size   | 50 MB                                                                                             |
| Files           | 500                                                                                               |
| Names           | No two the same once case and Unicode normalisation are ignored (`Logo.png` and `logo.png` clash) |
| Nested archives | None: a zip, or another archive, inside the package is refused                                    |

A file that would compress more than 100:1 is stored uncompressed instead, since the app refuses such entries as a zip bomb.

The same project always packs to the same bytes: files go in a fixed order, with fixed time stamps. So you can check a package by packing again and comparing.

### Checks before you share

- **The manifest.** Bump `version` for every release, as [semver](https://semver.org). Check `engines.notcho`: it says which notcho versions can run the plugin. See [the manifest](manifest.md).
- **Permissions.** Ask only for what you use. `notcho validate` warns about a permission you declare but never use, and fails on an API used without its permission. See [Permissions](permissions.md).
- **Tests.** `bun run test` runs them against the real core.

## Share it

There are two ways to share a plugin. The marketplace lists it for every notcho user: sign in with `notcho login`, link your signing key with `notcho keys link`, then upload with `notcho publish`. Every version is checked automatically and then reviewed by a person before it's published. You can also share the signed `.notchoplugin` file yourself: a download link, a GitHub release, a message.

Tell your users what the plugin does and why it needs each permission. The app shows them the list when they install it.

### Sign in to the marketplace

`notcho publish` uploads to the marketplace, which is being built. Set up a second factor (an authenticator app) on your account page on the marketplace website (`/account`, after signing in with an emailed link or GitHub) first, then sign in and link your signing key once:

```sh
bunx notcho login
bunx notcho keys link 123456
```

`notcho login` shows a code and opens the browser, where you approve it with a code from your authenticator app. It keeps a token that can publish in the OS keychain, beside your signing key. `notcho keys link` links that key to your account, with a fresh code from the authenticator app (here `123456`); the marketplace takes only uploads signed by a linked key. `notcho logout` ends the token and removes it from the keychain. `NOTCHO_MARKET_URL` points the CLI at another marketplace, such as one running locally.

### Publish to the marketplace

Pack and sign the version, then publish it. The first time, `--listing` creates the listing, which claims the plugin id:

```sh
bunx notcho pack --sign
bunx notcho publish --listing
```

```text
saved the listing com.example.focus
uploaded com.example.focus 1.0.0: pending
```

The listing's name and summary come from `name` and `description` in `notcho.json`. Add a `marketplace` section to `package.json` for the rest, or to change them; run `notcho publish --listing` again whenever you edit it:

```json
{
  "marketplace": {
    "kind": "both",
    "summary": "A focus timer in the notch.",
    "description": "Longer text for the listing's page.",
    "categories": ["productivity"],
    "homepage": "https://example.com/focus",
    "source": "https://github.com/example/focus",
    "support": "https://example.com/support",
    "icon": "https://example.com/focus/icon.png",
    "screenshots": ["https://example.com/focus/1.png"]
  }
}
```

`kind` is `plugin` (the default), `app` or `both`. To offer the standalone app too, make it `app` or `both`. The app must bundle the package the marketplace countersigned, so publish the plugin first, then build the app, then upload its builds, naming each after the command as `<os>=<file>`:

```sh
bunx notcho publish --wait
bunx notcho build --app --sign "Developer ID Application: …" --dmg
bunx notcho publish macos=dist/Focus.dmg windows=dist/Focus-windows.zip
```

Once the version is published, `--wait` saves the countersigned package over `<id>-<version>.notchoplugin`. `notcho build --app` packs again but keeps that file while your plugin's files are unchanged, so the app bundles it. The last `notcho publish` sees the version is uploaded already and uploads only the builds. A build that bundles another package is rejected; build the app again and upload it, and the new build replaces the rejected one.

Publish prints each build's size before uploading it; a large build can take a while on a slow connection. Each version goes to review first, so it shows as `pending`. Automated checks run first: they reject a package that no longer reads, isn't signed or carries malware, and a paid plugin (one with `license`) whose `engines.notcho` allows a notcho older than 1.0.0, which would run it free. A reviewer then approves or rejects it. `--wait` waits for review to end, asking every 30 seconds, and shows each state the version reaches. Once it is published, `--wait` also re-signs your update feed: the marketplace countersigns your package, which changes its bytes, so publish downloads the published package, checks it, has your signing key sign a feed listing it, and uploads that feed to the marketplace. With builds, `--wait` also waits for each build you uploaded and shows each state it reaches. It exits 0 when the version and its builds are published and the feed uploaded, 1 when review rejects the version or a build or something fails, and 3 when you stop it with Ctrl-C; they stay in review. An upload whose file the marketplace lost is rejected with `the uploaded file is missing; upload it again`, and you are mailed. A feed expires after 30 days: `notcho publish --feed` re-signs and uploads it for the version in `notcho.json`, once that version is published, without uploading anything else; `notcho publish --feed 1.2.0` does it for another published version. Your account page on the website also lists each listing's uploads with their state and the reviewer's reason, and makes API tokens (for CI, say) with a code from your authenticator app.

To withdraw a published version, pull it: `POST /v1/listings/<id>/versions/<version>/pull` with your publish token and `{ "reason": "…" }`. The store then offers the version before it, and the pulled version's files are no longer served; copies already installed keep running. If a reviewer blocks one of your versions, `GET /v1/listings/<id>/takedowns` shows it with its reason, and you can appeal once with `POST /v1/listings/<id>/blocks/<block>/appeal` and `{ "reason": "…" }`; a different reviewer answers. Pulling a version stops the marketplace serving your update feed while it lists that version: sign one for a published version, e.g. `notcho publish --feed 1.2.0`. A delisted listing takes no new upload or feed, and its feed and files are no longer served.

When the marketplace refuses an upload, publish shows why, with its code: for example `the listing has this version or a later one; raise the version (version_not_newer)`. Other codes are `id_taken` and `id_reserved` (the id belongs to another account), `invalid_package`, `unsigned`, `key_not_linked` (run `notcho keys link`), `too_large` and `rate_limited` (wait and try again).

## How a user installs it

On the Mac, the user can:

- double-click the `.notchoplugin` file,
- drag it onto notcho's menu bar item, or
- choose **Install Plugin…** from the menu bar item. They can pick several files at once.

The app checks the package again. It never trusts a package checked somewhere else. It checks the archive rules above, the manifest, `engines.notcho` against its own version, and `build.abi` against the bridge it speaks. A package without the `build` section wasn't made by `notcho build`, and is refused.

If the checks pass, the app asks the user. The prompt reads like this:

```text
Install "Focus" 1.0.0?
By Example. It asks to:
  ☐ Show alerts in the notch
  ☐ Keep its own data
                                   [Cancel]  [Install]
```

Each permission is a checkbox, and none is ticked. The user grants each one they want. A permission left unticked is denied. The plugin still installs, and calls that need it fail with `PermissionDeniedError`. So make your plugin work, or say what's missing, without its optional permissions.

Cancelling installs nothing. A prompt left unanswered for 10 minutes is cancelled the same way.

The new plugin is enabled and starts at once, unless 32 plugins are already enabled. Then it is installed disabled.

In development you don't need to pack at all: `notcho dev --app` side-loads the plugin straight into the running app. See [Run the app](developing.md#load-your-plugin-into-the-app).

## Updates

An update is a package with the same `id` as an installed plugin. The user installs it the same way, and the app asks again (spec §12.3). The prompt reads like this:

```text
Update "Focus" 1.0.0 to 1.1.0?
By Example. This replaces the installed plugin and keeps its data. It asks to:
  ☑ Show alerts in the notch
  ☑ Keep its own data
  ☐ Use the network
                                   [Cancel]  [Update]
```

### Update feeds

Rather than send each update by hand, publish a feed: the app checks it a minute after it starts, then once a day, and offers each new version through the same prompt. Add its address to `notcho.json`:

```json
{ "updates": "https://example.com/focus/feed.json" }
```

After packing a version (signed: a feed needs your key), write the feed from every package you still serve, and say where the packages are served from:

```sh
bunx notcho feed feed.json https://example.com/focus/ com.example.focus-1.0.0.notchoplugin com.example.focus-1.1.0.notchoplugin
```

Upload the packages to that folder and `feed.json` to the `updates` address. The feed expires 30 days after you write it (set `NOTCHO_FEED_DAYS` to 1 to 365 days for another span), and the app refuses an expired feed: that stops anyone who can block or replay your feed from holding your users on an old version unnoticed. So write and upload it again before then, from CI on a schedule for example, even when nothing changed.

The app picks the newest version above the installed one that its notcho runs (by each package's `engines.notcho`; a pre-release only for a user who runs one), downloads it, checks it is exactly the file the feed lists, and asks the user. A user who cancels isn't offered that version again, only a newer one. On the Mac, **Check for Plugin Updates…** in the menu bar item checks at once and says when nothing is new. The feed is signed with your key, so the app takes it only for a plugin it installed from you; it is checked as an update's package is, and the package's own signature again.

### Versions

- A **higher** version is a normal update.
- A **lower** version is a downgrade. The app titles it "Downgrade", and the button stays disabled until the user ticks **Install the older version anyway**.
- The **same** version also replaces the installed one, as an update.
- If the installed plugin's version can't be read, the update is refused. Uninstalling the old one clears it.

`engines.notcho` and `build.abi` are checked again at every launch, too. If the user moves to a notcho the plugin no longer supports, it is disabled with the reason in Settings → Plugins.

### Data

Storage is kept across updates. Your new version starts with whatever the old version stored. If you change the shape of what you store, read the old shape too, or keep a version number in your data and migrate it.

### What happens to a running plugin

If the plugin is enabled, the update stops the old version (its `onUnload` gets at most 1 s) and starts the new code. If it was disabled, by the user or after crashes, it stays disabled.

### If the update doesn't finish

Cancelling the prompt keeps the installed version and its grants exactly as they were. So does a failed update, such as a full disk: code and grants change together, or not at all.

## Permission changes

On an update, the prompt shows the new version's full permission list again:

| The permission is…                                | In the prompt                     |
| ------------------------------------------------- | --------------------------------- |
| asked for before and granted, and asked for again | ticked                            |
| asked for before and denied, and asked for again  | not ticked                        |
| new in this version                               | not ticked: the user must tick it |
| no longer asked for                               | not shown; its grant is revoked   |

What the user ticks replaces the old grants. So if you add a permission in an update, the user decides about it, and may say no. Treat a new permission as optional: check `usePermissions()` and explain in the UI why you need it.

After the install, the user can grant or revoke any permission in Settings → Plugins at any time. A running plugin notices on its next call, and `usePermissions()` re-renders with the new grants. See [Permissions](permissions.md#changing-their-mind).

## Uninstalling

When the user uninstalls a plugin, the app stops it (its `onUnload` gets at most 1 s), then deletes its code and its storage, then revokes its grants. A later install of the same id starts fresh.
