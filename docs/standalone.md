# Standalone apps

`notcho build --app` turns your plugin into your own Mac app: your name, your icon, your bundle id, and the plugin in the notch, without notcho installed. The fields come from the manifest's [`app` section](manifest.md#app). The design is in the [specification](../spec.md), §15.8 (single-app mode) and §18 (CLI), and [ADR 0030](adr/0030-standalone-apps-share-one-notch-through-a-hosting-handoff.md) (how several notcho apps share one notch).

## Start from the template

`create-notcho-app --standalone` makes a plugin project that is ready to be an app:

```bash
bunx create-notcho-app focus-timer --template timer --standalone
cd focus-timer
bun install
```

It adds to the usual project:

- an `app` section in `notcho.json` with the app's name, bundle id and icon. Change the bundle id's `com.example` to a domain of yours;
- `assets/icon.png`, a plain placeholder: replace it with your own square PNG of at least 1024 px (`notcho validate` checks it);
- three scripts: `bun run dev:standalone` ([Develop in your app](#develop-in-your-app)), `bun run build:app` ([Build the app](#build-the-app)) and `bun run sign`, which signs the app with your Developer ID, notarizes it and puts it in a DMG in one step ([Sign it](#sign-it) to [Notarize it](#notarize-it)).

`bun run sign` takes your credentials from the environment, so none is written in the project:

```bash
export DEVELOPER_ID="Developer ID Application: Ann Example (AB12CD34EF)"
export ASC_KEY_ID=ABC123DEFG ASC_ISSUER=69a6de7e-1111-2222-3333-444455556666 ASC_KEY_PATH=~/keys/AuthKey_ABC123DEFG.p8
bun run sign
```

```text
notcho pack: wrote com.example.focus-timer-0.1.0.notchoplugin (3 files)
notcho build --app: signed dist/Focus Timer.app as "Developer ID Application: Ann Example (AB12CD34EF)"
notcho build --app: wrote dist/Focus Timer.app
notcho build --app: wrote dist/Focus Timer.dmg
notcho build --app: notarizing dist/Focus Timer.dmg with Apple, which takes a few minutes
notcho build --app: notarized dist/Focus Timer.dmg and stapled its ticket
```

`dist/Focus Timer.dmg` is what you give people. The sections below say what each step does and where the certificate and the key come from.

## Build the app

In the plugin's folder:

```bash
bunx notcho build --app
```

```text
notcho pack: wrote com.example.focus-1.0.0.notchoplugin (3 files)
notcho build --app: wrote dist/Focus Timer.app
```

It packs the plugin, then copies the prebuilt notcho host (`@notcho/app-macos`, fetched once per notcho version and kept in a cache) into `dist/<app name>.app` with your plugin, name, icon and version. On a Mac the app is signed ad hoc, which is enough to run it on your own Mac. Nobody else's Mac will open it: for that, sign it with your Developer ID and notarize it.

On Windows and Linux the app is made but not signed: copy it to a Mac and sign it there. Windows doesn't keep the executable bit, so run `chmod +x "dist/<app name>.app/Contents/MacOS/notcho"` on the Mac first.

### Windows and Linux apps

Add `--os windows` or `--os linux` to make the app for that OS instead, on any OS:

```bash
bunx notcho build --app --os windows
```

```text
notcho build --app: not signed: sign Focus Timer.exe with your Authenticode certificate before you ship it
notcho build --app: wrote dist/Focus Timer-windows and dist/Focus Timer-windows.zip
```

It copies the notcho host for that OS (`@notcho/app-windows` or `@notcho/app-linux`, x86_64, fetched once per notcho version and kept in a cache). The folder holds that host renamed for your app (`Focus Timer.exe`, or `Focus Timer` on Linux), your plugin, its config and its icon; the zip holds the same folder. It runs as your app: its name and icon in the notification area or tray, its own Settings and data, and it shares the notch with notcho and other notcho apps as a Mac app does. notcho doesn't make installers (MSIX, AppImage, Flatpak) or sign Windows apps yet.

## Develop in your app

`notcho dev --standalone` runs your plugin in your own app while you work on it, so you see its name, icon and settings rather than notcho's:

```bash
bunx notcho dev --standalone
```

```text
notcho dev: opened dist/Focus Timer.app, a development build
notcho dev: waiting for Focus Timer's developer connection: turn on Developer Mode in its menu bar item's menu
notcho dev: allow com.example.focus in Focus Timer (Settings → Developer) to load it there
```

It builds a development copy of the app (it has Developer Mode and the developer connection, which a release build doesn't), signs it ad hoc and opens it. The first time, turn on Developer Mode in the app's menu bar item, and allow the plugin in its Settings → Developer; the app remembers both. Each save then reloads the plugin in the app and in the simulator, as `notcho dev --app` does with notcho.app. It runs one plugin, on a Mac only. Quit a copy of the app that's already running before you start. The development app always runs its own plugin, even while notcho.app or another notcho app hosts the notch: it takes no part in the hosting handoff, so its notch draws beside theirs, and no other app hands its plugin to it. Run `notcho build --app` before you ship: the development copy isn't for others.

## Sign it

You need a **Developer ID Application** certificate in your keychain, from your Apple Developer account (Certificates, Identifiers & Profiles). To see the ones you have:

```bash
security find-identity -v -p codesigning
```

Then name yours with `--sign`, in full, by a part of the name, or by its SHA-1 hash:

```bash
bunx notcho build --app --sign "Developer ID Application: Ann Example (AB12CD34EF)"
```

```text
notcho build --app: signed dist/Focus Timer.app as "Developer ID Application: Ann Example (AB12CD34EF)"
notcho build --app: wrote dist/Focus Timer.app
```

The app is signed with the hardened runtime, the App Sandbox entitlements every notcho app has, and a secure timestamp from Apple. notcho checks the identity is in your keychain before it builds anything, and stores nothing: the certificate stays in your keychain.

## Put it in a DMG

`--dmg` also writes `dist/<app name>.dmg`, a compressed disk image holding the app, signed with your identity when you give `--sign`:

```bash
bunx notcho build --app --sign "Developer ID Application: Ann Example" --dmg
```

## Notarize it

Notarization has Apple check the app for malware; without it, macOS warns people who download it. notcho uses an **App Store Connect API key**: make one in App Store Connect (Users and Access → Integrations → Team Keys, with the Developer role), and keep its key id, its issuer id and the `AuthKey_<key id>.p8` file, which Apple lets you download once.

```bash
bunx notcho build --app --dmg \
  --sign "Developer ID Application: Ann Example" \
  --notarize --key-id ABC123DEFG --issuer 69a6de7e-1111-2222-3333-444455556666 --key ~/keys/AuthKey_ABC123DEFG.p8
```

```text
notcho build --app: wrote dist/Focus Timer.dmg
notcho build --app: notarizing dist/Focus Timer.dmg with Apple, which takes a few minutes
notcho build --app: notarized dist/Focus Timer.dmg and stapled its ticket
```

It submits the DMG (or, without `--dmg`, the app zipped) with `xcrun notarytool`, waits for Apple's answer, and staples the ticket to what it submitted, so it opens without a network connection. notcho doesn't store the key: it passes the file's path to `notarytool` for this one run.

If Apple refuses it, the command fails with the submission's id and prints Apple's log, which names each problem. If `notarytool` can't sign in, check the key id, the issuer id and that the key hasn't been revoked.

## Updates

Your app can update itself with [Sparkle](https://sparkle-project.org), the update framework most Mac apps that aren't in the App Store use. notcho builds Sparkle into every app; it runs only in an app whose `notcho.json` has `app.updates`. You host two files, anywhere that serves HTTPS: the DMG, and `appcast.xml`, the feed that says which version is the latest and where to get it. The app checks the feed once a day (it asks the user whether to, on its second launch), and its menu has **Check for Updates…**. Sparkle checks that each download is signed by your key before it installs it.

You need Sparkle's tools once: download `Sparkle-2.11.1.tar.xz` from [its releases](https://github.com/sparkle-project/Sparkle/releases), unpack it, and put its `bin` folder on your `PATH`. Then make your signing key:

```bash
generate_keys
```

It keeps the private key in your login keychain, and prints the public key. Put the public key, and where the feed will be, in `notcho.json`:

```json
"app": {
  "name": "Focus Timer",
  "updates": {
    "feedUrl": "https://example.com/focus-timer/appcast.xml",
    "publicKey": "J9Hb4hMebM/q1U9sSv22uRo2sfvDzOIi+QXQH9+th2U="
  }
}
```

Keep the private key safe, and back it up (`generate_keys -x <file>` exports it): an app can only install updates signed with the key it was built with.

For each release, raise `version` (or `app.version`), and add `--appcast` to the build:

```bash
bunx notcho build --app --dmg --appcast --sign "Developer ID Application: Ann Example" \
  --notarize --key-id ABC123DEFG --issuer 69a6de7e-1111-2222-3333-444455556666 --key ~/keys/AuthKey_ABC123DEFG.p8
```

```text
notcho build --app: notarized dist/Focus Timer.dmg and stapled its ticket
notcho build --app: wrote dist/appcast.xml: upload it to https://example.com/focus-timer/appcast.xml, and Focus Timer.dmg beside it, to https://example.com/focus-timer/Focus%20Timer.dmg
```

After notarizing, it signs the DMG with Sparkle's `sign_update`, which reads your private key from the keychain (notcho never sees it), and writes a feed with this one version. Upload both files where it says: the DMG goes beside the feed. The feed lists the latest version only, which is all Sparkle needs; for release notes, delta updates or a history, make the feed with Sparkle's own `generate_appcast` instead.

On GitHub Actions, store the exported private key as a secret, `SPARKLE_PRIVATE_KEY`, and import it into the runner's keychain before the build: `echo "$SPARKLE_PRIVATE_KEY" >"$RUNNER_TEMP/sparkle.key" && generate_keys -f "$RUNNER_TEMP/sparkle.key" && rm "$RUNNER_TEMP/sparkle.key"`.

A development build (`notcho dev --standalone`) never updates itself.

When several notcho apps run, notcho or other standalone apps, only one draws the notch and shows the others' plugins. If your plugin can't run in the app that draws it (its `engines.notcho` or bridge ABI doesn't match, or the two apps are built with different major versions of notcho), it isn't shown until the older of the two apps updates, and that app asks its user to: your app with `app.updates` checks its feed and shows Sparkle's prompt. Ship updates when a new notcho comes out, so your app is never the older one for long.

## Release from GitHub Actions

Store these as repository secrets:

- `DEVELOPER_ID_P12`: your Developer ID Application certificate and its private key, exported from Keychain Access as a `.p12`, then `base64 -i certificate.p12`.
- `DEVELOPER_ID_P12_PASSWORD`: the password you exported it with.
- `DEVELOPER_ID`: the identity's name, such as `Developer ID Application: Ann Example (AB12CD34EF)`.
- `ASC_KEY`, `ASC_KEY_ID` and `ASC_ISSUER`: the `.p8` file's contents, the key id and the issuer id.

```yaml
name: Release the app
on:
  push:
    tags: ["v*"]
jobs:
  app:
    runs-on: macos-latest
    steps:
      - uses: actions/checkout@v5
      - uses: oven-sh/setup-bun@v2
      - run: bun install
      - name: Put the certificate in a keychain of its own
        env:
          P12: ${{ secrets.DEVELOPER_ID_P12 }}
          P12_PASSWORD: ${{ secrets.DEVELOPER_ID_P12_PASSWORD }}
        run: |
          keychain="$RUNNER_TEMP/signing.keychain-db"
          password="$(openssl rand -hex 16)"
          security create-keychain -p "$password" "$keychain"
          security set-keychain-settings -lut 3600 "$keychain"
          security unlock-keychain -p "$password" "$keychain"
          echo "$P12" | base64 --decode >"$RUNNER_TEMP/certificate.p12"
          security import "$RUNNER_TEMP/certificate.p12" -k "$keychain" -P "$P12_PASSWORD" -T /usr/bin/codesign
          security set-key-partition-list -S apple-tool:,apple: -k "$password" "$keychain"
          security list-keychains -d user -s "$keychain" login.keychain-db
          rm "$RUNNER_TEMP/certificate.p12"
      - name: Build, sign and notarize
        env:
          DEVELOPER_ID: ${{ secrets.DEVELOPER_ID }}
          ASC_KEY: ${{ secrets.ASC_KEY }}
          ASC_KEY_ID: ${{ secrets.ASC_KEY_ID }}
          ASC_ISSUER: ${{ secrets.ASC_ISSUER }}
        run: |
          echo "$ASC_KEY" >"$RUNNER_TEMP/AuthKey.p8"
          bunx notcho build --app --dmg --sign "$DEVELOPER_ID" \
            --notarize --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER" --key "$RUNNER_TEMP/AuthKey.p8"
          rm "$RUNNER_TEMP/AuthKey.p8"
      - uses: actions/upload-artifact@v4
        with:
          name: app
          path: dist/*.dmg
```

In a project from the template, the step's `bunx notcho build …` line can be `bun run sign`, which reads the same variables:

```bash
ASC_KEY_PATH="$RUNNER_TEMP/AuthKey.p8" bun run sign
```

The runner is thrown away after the job, keychain and key with it. Pin the actions to commit hashes once it works, as for any workflow that handles secrets.
