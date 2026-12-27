# Run the app and develop outside the repo

notcho isn't on npm yet, and the app isn't released. Until then a plugin takes the tools from a checkout of the repository, and you build notcho.app yourself. This page covers both: building and running the macOS app from a checkout, and working on a plugin in its own folder. [Getting started](getting-started.md) is the short path; [Testing plugins](testing.md) covers writing tests.

## Build the tools in the checkout

From the root of your checkout:

```bash
bun install
bun run --cwd apps/simulator build
cargo build --release -p notcho-dev-host -p notcho-test-host
```

```text
    Finished `release` profile [optimized] target(s) in 17.41s
```

The two hosts land in `target/release/`. Rebuild them after you pull changes to the Rust crates.

## Point the tools at the hosts

`notcho dev` starts the developer host and `notcho test` starts the test host. Neither comes with the checkout's `@notcho/cli` yet, so tell the tools where you built them:

```bash
# macOS and Linux, from the checkout's root
export NOTCHO_DEV_HOST="$PWD/target/release/notcho-dev-host"
export NOTCHO_TEST_HOST="$PWD/target/release/notcho-test-host"
```

```powershell
# Windows (PowerShell)
$env:NOTCHO_DEV_HOST = "$PWD\target\release\notcho-dev-host.exe"
$env:NOTCHO_TEST_HOST = "$PWD\target\release\notcho-test-host.exe"
```

Put the `export` lines, with the checkout's full path, in your shell's profile so new terminals have them. The dev host can instead be on your `PATH`.

Without `NOTCHO_DEV_HOST`, `notcho dev` stops with:

```text
notcho dev: notcho-dev-host wasn't found: put it on the PATH or set NOTCHO_DEV_HOST to it (in a checkout of the notcho repository, build it with cargo build --release -p notcho-dev-host)
```

Without `NOTCHO_TEST_HOST`, `notcho test` runs the test host built in the checkout's `target/release/`. Before you build it, each test fails with:

```text
error: The test host exited with code 1: notcho test-host: set NOTCHO_TEST_HOST to a test host: this @notcho/cli comes from a checkout of the notcho repository, which has no prebuilt notcho. Build one with cargo build --release -p notcho-test-host in /path/to/notchofw, then set NOTCHO_TEST_HOST=/path/to/notchofw/target/release/notcho-test-host
```

## Develop a plugin in its own folder

`create-notcho-app --local` creates a plugin anywhere and links it to the checkout:

```bash
cd ~/code
bun ~/notchofw/packages/create-notcho-app/src/bin.ts my-plugin --template timer --local ~/notchofw
```

```text
create-notcho-app: created My Plugin (com.example.my-plugin) from the timer template in /Users/you/code/my-plugin, with the packages of /Users/you/notchofw
Next:
  cd my-plugin
  bun install
  bun run dev
```

Its `package.json` takes `@notcho/sdk`, `@notcho/ui`, `@notcho/cli` and `@notcho/test` as `link:` dependencies on the checkout's `packages/`:

```json
"dependencies": {
  "@notcho/sdk": "link:/Users/you/notchofw/packages/sdk",
  "@notcho/ui": "link:/Users/you/notchofw/packages/ui"
},
```

`bun install` symlinks them, and its `postinstall` runs `notcho types`:

```text
notcho types: wrote .notcho/es2023.d.ts
```

Then `bun run dev` builds the plugin and starts the simulator:

```text
$ notcho dev
notcho build: wrote dist/index.js, dist/index.js.map and dist/notcho.json
notcho build: no problems found
notcho dev: the simulator is at http://127.0.0.1:49903/?token=94500f1846f4adf80ea4286d975c10e0
notcho dev: loaded com.example.my-plugin from /Users/you/code/my-plugin
```

Open the address in a browser. `bun run test` runs the tests; see [Testing plugins](testing.md).

### When to run `bun install` again

The linked packages are the checkout's own files, so most changes in the checkout show up in the plugin at once. Run `bun install` again:

- **in the checkout** after you pull, whenever `package.json` or `bun.lock` changed. The linked packages find their dependencies in the checkout's `node_modules`, so a stale one breaks the plugin too.
- **in the plugin** after you change its `package.json`, or after you move the checkout (the `link:` paths are absolute; create the plugin again or fix them by hand).
- **in the simulator** (`bun run --cwd apps/simulator build`) after you pull changes to `apps/simulator`.

### Check the setup

`bunx notcho doctor`, in the plugin's folder, checks everything at once and says what to do about each problem. In a terminal without the environment variables, before you build the hosts:

```text
ok    Bun 1.4.5
ok    @notcho/cli and @notcho/sdk 0.0.0
warn  notcho.app isn't running, or its developer connection is off (Settings → Developer)
fail  notcho-dev-host wasn't found: put it on the PATH or set NOTCHO_DEV_HOST to it (in a checkout of the notcho repository, build it with cargo build --release -p notcho-dev-host)
fail  set NOTCHO_TEST_HOST to a test host: this @notcho/cli comes from a checkout of the notcho repository, which has no prebuilt notcho. Build one with cargo build --release -p notcho-test-host in /path/to/notchofw, then set NOTCHO_TEST_HOST=/path/to/notchofw/target/release/notcho-test-host
ok    the simulator UI is built, in /path/to/notchofw/packages/cli/simulator
warn  notcho.app isn't in /Applications (set NOTCHO_APP to one built elsewhere): engines.notcho isn't checked against it
```

## Hot reload and hot restart

`notcho dev` rebuilds a plugin when you save, and **hot-reloads** it: the new code runs with the state the old one had. Each component keeps its `useState`, `useReducer` and `useRef` values while its place in the tree and its hooks stay the same, like React Fast Refresh. Edit what a component renders and its state stays; add, remove or reorder its hooks and that component starts afresh, with everything below it. Keyed stores (`store(initial, { key })`) keep their values too, and effects run again. A value JSON can't hold (a function, a class instance, a `Map`) can't be carried over: that hook starts from its initial value, and the console says so.

A **hot restart** starts the plugin afresh: every hook and store from its initial value, then `onLoad` again. Persisted storage stays; clear it in the simulator's storage panel.

In the terminal `notcho dev` runs in:

| Key | What it does                                                    |
| --- | --------------------------------------------------------------- |
| `r` | Hot reload: rebuild and reload every plugin, keeping its state. |
| `R` | Hot restart: rebuild and start every plugin afresh.             |
| `o` | Open the simulator in the browser (even with `--no-open`).      |
| `c` | Clear the console.                                              |
| `q` | Quit (as Ctrl-C does).                                          |
| `h` | List these keys.                                                |

The keys work only in a terminal; `--no-keys` turns them off. The simulator has the same **Hot reload** and **Hot restart** buttons, which reload the code last built. With `--app`, notcho.app gets the same reloads and restarts. Each reload says how long it took, from the rebuild's start:

```text
notcho dev: reloaded com.example.focus in 182 ms
```

A save whose build fails changes nothing: the last build keeps running and the error shows over the simulator. If the restored state makes the new code throw while it renders, the plugin starts afresh instead, with a warning in the console. The notch stays as it was through a reload or restart: an open panel stays open on the plugin's page, and the plugin keeps the compact slots if it had them.

## Build and run the macOS app

notcho.app is built with Xcode from [`hosts/macos`](https://github.com/notchonotchodotdev/notchofw/tree/main/hosts/macos). You need macOS 14 or later, the full Xcode (not only the Command Line Tools), and [XcodeGen](https://github.com/yonaskolb/XcodeGen), which writes the Xcode project from `project.yml`:

```bash
brew install xcodegen
```

`xcodebuild` uses the Xcode that `xcode-select -p` prints. If that is `/Library/Developer/CommandLineTools`, point it at Xcode for the session with `DEVELOPER_DIR`:

```bash
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
```

The quickest build is the app's smoke test. It builds the core for Swift (`hosts/macos/NotchoCoreFFI/build.sh`), generates the project, builds the app, launches it, checks that it reaches the core, and quits it:

```bash
bash hosts/macos/smoke.sh
```

```text
notcho launched: host kit 0.0.0, core 1.0.0, protocol [1], bridge ABI 1
the app launched and keeps running
```

The steps it runs, to do them one at a time:

```bash
bash hosts/macos/NotchoCoreFFI/build.sh
bash hosts/macos/generate.sh
xcodebuild -quiet -project hosts/macos/notcho.xcodeproj -scheme notcho -configuration Debug \
  -onlyUsePackageVersionsFromResolvedFile -destination "platform=macOS,arch=$(uname -m)" -derivedDataPath hosts/macos/build/DerivedData build
```

`NotchoCoreFFI/build.sh` builds the Rust core as a static library and generates its Swift bindings; run it again after the core changes. The app lands in:

```text
hosts/macos/build/DerivedData/Build/Products/Debug/notcho.app
```

Start it with:

```bash
open hosts/macos/build/DerivedData/Build/Products/Debug/notcho.app
```

It is a menu bar app: it has no Dock icon, and its menu and Settings are in the menu bar. To open it from Finder or Spotlight, copy it to `/Applications`; `notcho doctor` also looks for it there, to check `engines.notcho`. To check the app where Xcode built it instead, point `NOTCHO_APP` at it (from the checkout's root, in the terminal you run `notcho doctor` in):

```bash
export NOTCHO_APP="$PWD/hosts/macos/build/DerivedData/Build/Products/Debug/notcho.app"
```

`NOTCHO_APP` comes ahead of `/Applications`; when the path doesn't exist, `notcho doctor` fails rather than checking another app. `notcho dev --app` doesn't need it: it talks to whichever notcho.app is running.

## Build and run the Windows app

The Windows host (1.1, [ADR 0025](adr/0025-windows-host-in-rust-on-windows-rs.md)) is the `notcho-windows` crate in `hosts/windows`. So far it starts the core and shows the island's empty window. On Windows 11, from the checkout's root:

```powershell
cargo run -p notcho-windows
```

It keeps its data in `%LOCALAPPDATA%\notcho`. Its smoke test, in `bun run verify-gates` on Windows (`hosts/smoke.integration.test.ts`), builds it, launches it with a temporary `LOCALAPPDATA`, checks that it reaches the core and keeps running, and quits it. On macOS and Linux the crate builds to an app that does nothing; only its pure library runs there, in the tests.

## Build and run the Linux app

The Linux host (1.2, [ADR 0026](adr/0026-linux-host-on-gtk4-with-layer-shell-and-an-x11-fallback.md)) is the `notcho-linux` crate in `hosts/linux`. It starts the core and draws an island per monitor: a layer surface where the compositor has layer-shell (KDE, wlroots), else an override-redirect window on X11, through Xwayland on GNOME. It builds against GTK 4.14 or newer and gtk4-layer-shell, which every Rust build of the workspace on Linux needs (`bun run test`, `check` and `coverage` too). On Debian or Ubuntu:

```bash
sudo apt-get install libgtk-4-dev libgtk4-layer-shell-dev xvfb
cargo run -p notcho-linux
```

It keeps its data in `$XDG_DATA_HOME/notcho`, by default `~/.local/share/notcho`. Its smoke test, in `bun run verify-gates` on Linux (`hosts/smoke.integration.test.ts`), builds it, starts Xvfb, launches it there with a temporary `HOME`, checks that it reaches the core and keeps running, and quits both. On macOS and Windows the crate builds to an app that does nothing; only its pure library runs there, in the tests.

## Load your plugin into the app

With the app running:

1. Open Settings → Developer and turn on **Developer connection**.
2. In the plugin's folder, run:

   ```bash
   bun run dev --app
   ```

3. The first time, the app asks whether to allow the plugin, naming its id. Approve it in Settings → Developer. Each plugin is asked about once, since its id picks the storage and permissions it gets.

Each save then reloads the plugin in the simulator and in the notch. Ctrl-C unloads it from the app.

If the app isn't running, or its developer connection is off, `notcho dev` stops before it builds anything:

```text
$ notcho dev --app
notcho dev: notcho.app isn't running, or its developer connection is off (Settings → Developer)
error: script "dev" exited with code 1
```

If it says the token is stale, turn the developer connection off and on, and run it again. On Windows and Linux, `--app` reaches the notcho app the same way: it finds the connection file in notcho's data folder (`%LOCALAPPDATA%\notcho` on Windows, `$XDG_DATA_HOME/notcho` or `~/.local/share/notcho` on Linux).

To run the plugin in your own standalone app instead of notcho.app, use `notcho dev --standalone`: see [Standalone apps](standalone.md#develop-in-your-app).
