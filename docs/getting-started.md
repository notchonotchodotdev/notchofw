# Getting started

This guide takes you from nothing to a plugin running in the simulator. It works the same on macOS, Windows and Linux.

> notcho is pre-alpha. The packages aren't on npm yet, so for now a plugin takes them from a checkout of this repository: either it lives inside the checkout, or `--local` links it to one from any folder. Once they are published, `bunx create-notcho-app` works from any folder and the checkout steps go away.

## 1. Install the tools

You need:

- [Git](https://git-scm.com/downloads).
- [Bun](https://bun.sh) 1.2.0 or later. Check with `bun --version`.
- [Rust](https://rustup.rs). The repository pins the version in `rust-toolchain.toml`; `rustup` picks it up by itself.

## 2. Get the repository

```bash
git clone https://github.com/notchonotchodotdev/notchofw.git
cd notchofw
bun install
```

Then build the three programs the tools start: the simulator's page, the developer host behind `notcho dev` and the test host behind `notcho test`.

```bash
bun run --cwd apps/simulator build
cargo build --release -p notcho-dev-host -p notcho-test-host
```

The two hosts land in `target/release/`. Tell the tools where they are (the dev host may instead be on your `PATH`; without `NOTCHO_TEST_HOST`, `notcho test` runs the test host built in the checkout):

```bash
# macOS and Linux
export NOTCHO_DEV_HOST="$PWD/target/release/notcho-dev-host"
export NOTCHO_TEST_HOST="$PWD/target/release/notcho-test-host"
```

```powershell
# Windows (PowerShell)
$env:NOTCHO_DEV_HOST = "$PWD\target\release\notcho-dev-host.exe"
$env:NOTCHO_TEST_HOST = "$PWD\target\release\notcho-test-host.exe"
```

## 3. Create a plugin

Create the project in the `examples/` folder. That folder is part of the repository's Bun workspace, so `@notcho/sdk`, `@notcho/cli` and `@notcho/test` come from your checkout.

```bash
bun packages/create-notcho-app/src/bin.ts examples/my-plugin --template timer
bun install
cd examples/my-plugin
```

Or create it in any folder outside the checkout, and link the packages to it with `--local` and the checkout's path:

```bash
cd ~/code
bun ~/notchofw/packages/create-notcho-app/src/bin.ts my-plugin --template timer --local ~/notchofw
cd my-plugin
bun install
```

`--local` writes `link:` dependencies on the checkout's `packages/sdk`, `packages/ui`, `packages/cli` and `packages/testing`, so `bun install` symlinks them: a change in the checkout shows up in the plugin at once, and the packages find their own dependencies in the checkout's `node_modules` (so run `bun install` in the checkout first).

There are three templates, each showing something beside the notch and in the panel it opens into: `minimal` (an icon, a word and a greeting), `timer` (a 25-minute countdown with Start, Pause and Reset that keeps its end time, so it stays right across sleep) and `network-widget` (a `fetch` from an allowed host). Each project's README says what its template shows. The name is the last folder of the path: 1–40 lowercase letters, digits and single dashes, starting and ending with a letter or digit.

You get:

```text
my-plugin/
├── src/index.tsx        the plugin
├── src/index.test.tsx   its test
├── notcho.json          the manifest: id, name, permissions
├── biome.json           lint and format, rules of hooks on
├── package.json
├── tsconfig.json        points your editor at the two below
├── tsconfig.src.json    the sandbox's library: no DOM, no Node
├── tsconfig.test.json   the tests: Bun's types and @notcho/test's matchers
├── AGENTS.md            instructions for coding agents
├── CLAUDE.md            imports AGENTS.md, for Claude Code
└── README.md
```

Working with a coding agent? Claude Code, Codex and OpenCode read `AGENTS.md` (Claude Code through `CLAUDE.md`), so they know the sandbox's rules and how to check their work before you ask. The whole of these docs is also one file for them: [`llms-full.txt`](https://notchonotcho.dev/llms-full.txt).

## 4. Run it

```bash
bun run dev
```

`notcho dev` builds the plugin, starts the simulator and prints its address. Open it in a browser. Hover the notch or click it to expand it. To see it beside other plugins, add `--fixtures`: it also loads a few built-in ones (an active compact one, an alert and a persistent one). `--port 5173` serves the simulator on a port of your choice, and `--no-open` only prints its address. Emulated OS picks the OS the plugin runs as (yours by default); changing it reloads the plugin. Edit `src/index.tsx` and save: the plugin reloads and keeps its stores.

To run it in the real notch too, on macOS, [build and open notcho.app](developing.md#build-and-run-the-macos-app), turn on Settings → Developer → Developer connection, and run:

```bash
bun run dev --app
```

It also streams the plugin to the app. The first time, notcho.app asks whether to allow it, naming its id: approve it in Settings → Developer. Each plugin is asked about on its own, since its id picks the storage and permissions it gets. Each save then reloads the plugin in the app as well, without asking again. Ctrl-C unloads it. If `notcho dev` says the app isn't running or its connection is off, or that the token is stale, turn the developer connection off and on and run it again. On Windows and Linux, `--app` connects to the notcho app the same way.

## 5. Change something

Open `src/index.tsx`. A plugin is a set of components, one per slot of the notch, passed to `definePlugin`:

```tsx
import { definePlugin, Icon, Stack, Text } from "@notcho/sdk";

function Expanded() {
  return (
    <Stack direction="row" spacing={8} align="center" padding={16}>
      <Icon name="sun" color="yellow" />
      <Text style="headline">Good morning</Text>
    </Stack>
  );
}

export default definePlugin({ expanded: Expanded });
```

Save, and the simulator shows the new text. [Components](components.md) lists everything you can draw, and [the SDK guide](sdk.md) covers state, storage and the host APIs.

## 6. Test it

```bash
bun run test
```

`notcho test` runs `bun test` against the real core, in the test host. The template's test renders the plugin, checks what it shows beside the notch, opens it, presses a button and checks the text with the `toContainText` and `toHaveNode` matchers. [Testing plugins](testing.md) covers the whole API: time, sleep and wake, mocks and matchers.

## 7. Build and pack it

```bash
bun run build   # type-checks, bundles to dist/ and validates
bun run pack    # writes <id>-<version>.notchoplugin
```

`notcho build` stops on a type error, a global the sandbox doesn't have, a `Pressable` or an icon-only button without an `accessibilityLabel`, an `Image` without an `accessibilityValue`, or an API used without its permission in `notcho.json`. The `.notchoplugin` file is what users install. [Publishing](publishing.md) covers sharing it and shipping updates.

## Something went wrong?

Run `bunx notcho doctor` in the plugin's folder first: it checks Bun, the package versions, both hosts, the simulator page and the notcho app's developer connection (and, on macOS, notcho.app's version), and prints the command that fixes each problem.

- **`notcho-dev-host wasn't found`**, or a test failing with **`The test host exited with code 1: notcho test-host: set NOTCHO_TEST_HOST to a test host`**: step 2's environment variables aren't set in this terminal. [Run the app and develop outside the repo](developing.md#point-the-tools-at-the-hosts) has the details.
- **`the simulator UI isn't built`**: run `bun run --cwd apps/simulator build` in the repository.
- **`PermissionNotDeclaredError`**: add the permission to `permissions` in `notcho.json`. See [Permissions](permissions.md).
- **`Cannot find name 'Intl'`** (or `document`, `process`, …): the sandbox doesn't have it. See [what the sandbox provides](sdk.md#sandbox-globals).

## Next

- [`examples/hello-notch`](https://github.com/notchonotchodotdev/notchofw/tree/main/examples/hello-notch): a small plugin with compact and expanded slots, a button and tests, walked through line by line.
- [Testing plugins](testing.md): every action, mock and matcher of `@notcho/test`.
- [Run the app and develop outside the repo](developing.md): build notcho.app and link a plugin to a checkout.
- [SDK](sdk.md): every export, hook, API and error.
- [Components](components.md): every component and its props.
- [Manifest](manifest.md) and [Permissions](permissions.md).
- [Presentation](presentation.md): slots, pages, priority and alerts.
- [Publishing](publishing.md): pack, share and update a plugin.
- [Architecture](architecture.md): how the core, the sandbox and the hosts fit together.
- The [specification](../spec.md) has the full design.
