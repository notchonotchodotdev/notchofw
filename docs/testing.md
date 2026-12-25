# Testing plugins

`@notcho/test` runs your plugin in the real core and sandbox, through the test host, and lets a test drive it the way a user and the system would: open the notch, press buttons, let time pass, put the Mac to sleep. Time is virtual, so a 25-minute timer is tested in milliseconds.

This page assumes a project made by `create-notcho-app` and a test host that `notcho test` can find. [Getting started](getting-started.md) sets both up; [Run the app and develop outside the repo](developing.md) covers `NOTCHO_TEST_HOST`.

## A first test

Every new project has one in `src/index.test.tsx`. This is the one in [`examples/hello-notch`](https://github.com/notchonotchodotdev/notchofw/tree/main/examples/hello-notch):

```ts
import { expect, test } from "bun:test";
import { fileURLToPath } from "node:url";
import { render } from "@notcho/test";

// The plugin's folder, found from this file, so the tests run from any working directory.
const plugin = fileURLToPath(new URL("..", import.meta.url));

test("pins the clock beside the notch, and unpins it", async () => {
  const rendered = await render(plugin);
  expect(rendered.getTree("compactLeading")?.props).toMatchObject({ name: "sun" });
  expect(rendered.getTree("compactTrailing")?.props).toMatchObject({ style: "clock" });
  await rendered.expand();
  await rendered.press(rendered.getByText("Pin the clock"));
  await rendered.press(rendered.getByText("Unpin the clock"));
  expect(() => rendered.getByText("Pin the clock")).not.toThrow();
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});
```

`render(plugin)` builds the plugin in the folder, starts a test host and loads it. It resolves once the plugin has rendered. End each test with `unmount()`, which stops the host, and check `rendered.errors` before it: an error thrown inside the plugin lands there, not in your test.

`render` takes several folders too (`render([a, b])`), to test plugins side by side; queries then search all of them, and `getTree(slot, id)` picks one.

## Run the tests

```bash
bun run test
```

```text
$ tsc -p tsconfig.test.json && notcho test
bun test v1.4.5 (a7733435c)

 1 pass
 0 fail
 3 expect() calls
Ran 1 test across 1 file. [318.00ms]
```

The script type-checks the tests first (see [typed tests](#typed-tests)), then runs `notcho test`, which is `bun test` with `@notcho/test`'s matchers preloaded. Pass part of a path to run only matching files:

```bash
bunx notcho test src/index
```

## Find what's on screen

The notch starts closed, showing the compact slots. `expand()` opens it, so the `expanded` slot shows.

| Query                      | Returns                                                                                                                                              |
| -------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| `getByText(text)`          | The one element whose text (a `Text`'s value, a `Button`'s label) is `text`, or matches a `RegExp`. Throws on none or many.                          |
| `getByLabel(label)`        | The same, by accessibility label, else a control's label or placeholder.                                                                             |
| `getTree(slot, plugin?)`   | A slot's current tree as a plain node (`{ type, props, children }`), or `null`.                                                                      |
| `state`                    | The notch's state: `idle`, `compact`, `expanded`, …                                                                                                  |
| `errors`, `logs`, `alerts` | What the plugins threw, logged, and asked to alert, in order.                                                                                        |
| `accessibilityWarnings`    | Each control on screen with no name VoiceOver can read (a `Pressable` is named by the text inside it, too), skipping `accessibilityHidden` subtrees. |

The host draws `DateText` and `Timer` itself, so their text isn't in the tree; check the node's props instead (`toHaveNode`, below).

## Act like a user

Each action resolves once the plugins it reached have settled, so the next line sees the new tree.

| Action                              | What it does                                                                                                                               |
| ----------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| `hover()`, `expand()`, `collapse()` | The pointer enters the notch; enters and clicks it; leaves the notch and clicks outside the open panel, so a queued alert can show (§9.4). |
| `pressHotkey()`                     | The user's notcho hotkey.                                                                                                                  |
| `press(element)`                    | Presses a `Button` or `Pressable`, or chooses a `MenuItem`. Rejects if it isn't visible or can't be pressed.                               |
| `toggle(element, value?)`           | Sets a `Toggle`; by default to the opposite of its value.                                                                                  |
| `slide(element, value)`             | Moves a `Slider`, then lets go (`onCommit`).                                                                                               |
| `type(element, text)`               | Types `text` into a `TextField`, as its whole new value.                                                                                   |

## Control time and the system

Timers run on virtual time, which only moves when the test says so.

| Call                                   | What it does                                                                                   |
| -------------------------------------- | ---------------------------------------------------------------------------------------------- |
| `advanceTime(ms)`                      | Lets `ms` pass: each timer due meanwhile fires at its own time, in order.                      |
| `setClock(date)`                       | Moves the wall clock `Date` reads, as the user or NTP does. Timers keep their deadlines.       |
| `sleep()`, `wake()`                    | The Mac sleeps (the notch hides, timers stop) and wakes (timers that fell due fire once each). |
| `lockScreen()`, `unlockScreen()`       | The screen locks and unlocks.                                                                  |
| `setFullScreen(on)`                    | A full-screen app covers the notch's display, or stops.                                        |
| `setDisplays(displays)`                | Replaces the displays; loaded plugins hear of it.                                              |
| `grant(permissions, id?)`, `deny(...)` | Grants or takes back permissions, as the user does in Settings.                                |

From [`examples/focus`](https://github.com/notchonotchodotdev/notchofw/tree/main/examples/focus/src/index.test.tsx), a 25-minute session asleep across its end completes on wake:

```ts
test("a session asleep across its end completes on wake", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Start"));
  await rendered.advanceTime(10 * MINUTE);
  await rendered.sleep();
  await rendered.advanceTime(60 * MINUTE);
  await rendered.wake();
  await rendered.expand();
  // The ring's once-a-second render fires on wake too, so the session's frame comes a render later.
  await rendered.advanceTime(RENDER_MS);
  expect(shown(rendered)).toEqual({ phase: "Short break", endsAt: null });
  await done(rendered);
});
```

and the wall clock jumping past the end finishes it within a second:

```ts
await rendered.press(rendered.getByText("Start"));
await rendered.advanceTime(10 * MINUTE);
await rendered.setClock(new Date(60 * MINUTE));
expect(shown(rendered).phase).toBe("Work");
await rendered.advanceTime(1000 + RENDER_MS);
expect(shown(rendered).phase).toBe("Short break");
```

A render a timer sets off arrives in a 0 ms timer, which the sandbox clamps to 4 ms, so the example advances 4 ms more before it looks.

Your plugin's CPU allowance also earns back on this clock: about a second of the plugin's CPU time with no `advanceTime` (a loop of some 180,000 presses) gets its jobs refused, as an error saying it used more than its share of CPU time. A test that long lets time pass now and then, say `advanceTime(2000)` every 10,000 events.

## Start from a known world

`render`'s second argument sets up what the plugin finds when it loads:

| Option        | What it is                                                                                                                                                                                                                  |
| ------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `fetch`       | The responses `fetch` gets: `{ url, method?, status?, headers?, body? }`. The latest match wins. A request none matches fails the action it happened in.                                                                    |
| `clipboard`   | The text on the clipboard.                                                                                                                                                                                                  |
| `storage`     | What each plugin's store holds, by plugin id.                                                                                                                                                                               |
| `clock`       | The wall time `Date` reads from the start, `onLoad` included. By default the Unix epoch.                                                                                                                                    |
| `permissions` | What the user granted each plugin, by id. A plugin left out gets everything its manifest declares.                                                                                                                          |
| `settings`    | The user's settings, as in notcho's settings file.                                                                                                                                                                          |
| `display`     | The display; by default a 14-inch MacBook Pro.                                                                                                                                                                              |
| `platform`    | The OS plugins run as: `"macos"` (the default, whatever OS runs the test), `"windows"` or `"linux"`. `environment` is always `"test"`.                                                                                      |
| `preferences` | The user's preferences, any of them; the rest are fixed: `languages: ["en"]`, `"ltr"`, `"light"`, Reduce Motion and Increase Contrast off. `languages` picks the catalog `t()` reads; the plugin's `locales/` load with it. |
| `mode`        | The mode plugins build in, whose `.env` files they read: `notcho test --mode`'s, else `"development"` ([Environments](environments.md)).                                                                                    |
| `flavor`      | The flavor of `notcho.config.ts` plugins build as: `notcho test --flavor`'s, else none.                                                                                                                                     |

During a test, `mockFetch(mock)` adds a response, `setClipboard(text)` replaces the clipboard and `setPreferences(preferences)` changes the preferences it names. `rendered.clipboard` reads the clipboard's text: what the test put there (with the `clipboard` option or `setClipboard`), or what a plugin last copied.

From `examples/focus`, a session stored while running resumes on load:

```ts
test("a stored running session resumes on load, and completes at its end", async () => {
  const stored = { phase: "work", cycle: 0, endsAt: 10 * MINUTE, remaining: 25 * MINUTE };
  const rendered = await open({ storage: { [ID]: { timer: stored } } });
  expect(shown(rendered)).toEqual({ phase: "Work", endsAt: 10 * MINUTE });
  expect(() => rendered.getByText("Pause")).not.toThrow();
  await rendered.advanceTime(10 * MINUTE + RENDER_MS);
  expect(shown(rendered).phase).toBe("Short break");
  await done(rendered);
});
```

The `network-widget` template's test mocks its one request:

```ts
const rendered = await render(plugin, { fetch: [{ url: "https://api.example.com/quote", body: "Stay curious" }] });
```

## Matchers

`notcho test` adds three matchers to `expect`. Each takes what `render()` returned, or an element a query found (to look only under it).

| Matcher                                 | Passes when                                                                                        |
| --------------------------------------- | -------------------------------------------------------------------------------------------------- |
| `toContainText(text)`                   | Some text or button label contains `text`, or matches a `RegExp`.                                  |
| `toHaveNode({ type, props? })`          | Some node has the type and every prop given (compared deeply).                                     |
| `toHaveAlerted({ plugin?, duration? })` | Some plugin asked to alert with `notch.expand`, shown or not. Takes only what `render()` returned. |

This test uses all of them, along with the `fetch`, `clipboard` and `storage` mocks. The plugin declares `network` (for `api.example.com`), `storage`, `clipboard.write` and `notch.alert`, keeps a `persistedStore("visits", 0)`, and shows an `Icon name="star"`, a quote, the visit count and three buttons:

```ts
import { expect, test } from "bun:test";
import { fileURLToPath } from "node:url";
import { render } from "@notcho/test";

const plugin = fileURLToPath(new URL("..", import.meta.url));
const ID = "com.example.showcase";

test("fetches, copies and alerts", async () => {
  const rendered = await render(plugin, {
    fetch: [{ url: "https://api.example.com/quote", body: "Stay curious" }],
    clipboard: "old text",
    storage: { [ID]: { visits: 41 } },
  });
  await rendered.expand();
  expect(rendered).toContainText("Visits: 41");
  expect(rendered).toHaveNode({ type: "Icon", props: { name: "star" } });

  await rendered.press(rendered.getByText("Refresh"));
  expect(rendered).toContainText(/curious/);

  await rendered.press(rendered.getByText("Copy"));
  expect(rendered.clipboard).toBe("Stay curious");

  expect(rendered).not.toHaveAlerted();
  await rendered.press(rendered.getByText("Ping"));
  expect(rendered).toHaveAlerted({ plugin: ID, duration: 3000 });

  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});
```

`toHaveAlerted({ duration: null })` matches an alert asked for with the default duration.

## Typed tests

The plugin's `tsconfig.src.json` describes the sandbox: no DOM, no Node. Tests run in Bun, so they have their own `tsconfig.test.json`, which adds Bun's types and the matchers' types from `@notcho/test/bun.d.ts`:

```json
{
  "compilerOptions": {
    "target": "ES2023",
    "module": "ESNext",
    "moduleResolution": "bundler",
    "strict": true,
    "noEmit": true,
    "allowImportingTsExtensions": true,
    "types": ["bun"],
    "jsx": "react-jsx",
    "jsxImportSource": "@notcho/sdk"
  },
  "files": ["node_modules/@notcho/test/bun.d.ts"],
  "include": ["src/**/*.test.tsx"]
}
```

The project's `tsconfig.json` refers to both configs, so your editor checks a test with `tsconfig.test.json` and the plugin with `tsconfig.src.json`. `bun run test` runs `tsc -p tsconfig.test.json` before the tests, so a wrong matcher argument stops it:

```text
src/fail.test.tsx(26,25): error TS2345: Argument of type 'number' is not assignable to parameter of type 'string | RegExp'.
```

If you keep tests outside `src/`, add their folder to `include`.

## When a test fails

The errors say what is on screen. A query that finds nothing lists every text rendered:

```text
error: No element with text "Goodbye". Text rendered: "No quote yet" (com.example.showcase, expanded), "Visits: 0" (com.example.showcase, expanded), "Refresh" (com.example.showcase, expanded), "Copy" (com.example.showcase, expanded), "Ping" (com.example.showcase, expanded).
```

A matcher that fails shows the closest node, what differs, and the whole tree:

```text
error: expect(received).toHaveNode(expected)

No Icon with {"name":"moon","color":"yellow"} is rendered. The closest is expanded > Stack[0] > Icon[0] (com.example.showcase):
  - name: "moon"
  + name: "star"
Rendered:
  com.example.showcase, expanded:
    Stack
      Icon
      Text "No quote yet"
      Text "Visits: 0"
      Button "Refresh"
      Button "Copy"
      Button "Ping"
```

More to check when a test fails:

- **Nothing in `expanded`.** The notch starts closed: call `expand()` first.
- **The text you expect is one step behind.** A render a timer sets off comes 4 ms after it; advance a few ms more.
- **`rendered.errors` isn't empty.** The plugin threw; print `rendered.errors` to see what. `rendered.logs` has what it logged.
- **A `fetch` fails.** No mock matched the URL and method; add one to `fetch` or call `mockFetch`.
- **`The test host exited with code 1: notcho test-host: set NOTCHO_TEST_HOST to a test host`**, or `…/bin/notcho is missing`: `notcho test` can't find a test host. Set `NOTCHO_TEST_HOST`; see [Run the app and develop outside the repo](developing.md#point-the-tools-at-the-hosts).
- Print a tree with `console.log(JSON.stringify(rendered.getTree("expanded"), null, 2))`.
