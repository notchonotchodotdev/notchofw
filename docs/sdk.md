# The SDK: `@notcho/sdk`

Everything a plugin imports comes from `@notcho/sdk`. JSX compiles against `@notcho/sdk/jsx-runtime`, which the template's `tsconfig.src.json` sets up (`"jsxImportSource": "@notcho/sdk"`). This page lists every export. The design behind it is in the [specification](../spec.md), §10–§13.

## A whole plugin

```tsx
import { Button, DateText, definePlugin, Icon, notch, Spacer, Stack, store, Text, useStore } from "@notcho/sdk";

const endsAt = store<number | null>(null, { key: "endsAt" });

function Leading() {
  return <Icon name="timer" color="orange" />;
}

function Trailing() {
  const end = useStore(endsAt);
  return end ? <DateText date={end} style="timer" countsDown /> : null;
}

function Expanded() {
  const end = useStore(endsAt);
  const toggle = () => {
    endsAt.set(end ? null : Date.now() + 25 * 60_000);
    void notch.setActive(!end);
  };
  return (
    <Stack direction="row" spacing={16} align="center" padding={16}>
      <Text style="headline">Focus</Text>
      <Spacer />
      <Button icon={end ? "stop" : "play"} accessibilityLabel={end ? "Stop" : "Start"} onPress={toggle} />
    </Stack>
  );
}

export default definePlugin({
  compact: { leading: Leading, trailing: Trailing },
  expanded: Expanded,
  compactSize: "small",
  expandedSize: { width: 360, height: 96 },
});
```

## `definePlugin(definition)`

Defines the plugin. Export what it returns as the bundle's default export. A bundle defines one plugin: calling `definePlugin` twice throws.

`PluginDefinition` fields, all optional:

| Field          | Type                                                    | Notes                                                                                     |
| -------------- | ------------------------------------------------------- | ----------------------------------------------------------------------------------------- |
| `compact`      | `{ leading?: SlotComponent; trailing?: SlotComponent }` | The two small slots beside the notch. They are clipped to the notch's height.             |
| `expanded`     | `SlotComponent`                                         | The panel the notch opens into.                                                           |
| `compactSize`  | `"small" \| "medium" \| "large" \| { width }`           | Default `"medium"`.                                                                       |
| `expandedSize` | `"small" \| "medium" \| "large" \| { width, height }`   | Default `"medium"`. In points.                                                            |
| `appearance`   | `NotchAppearance`                                       | Corner radii, position, offset, background, border, shadow, spring. Left out: the user's. |
| `onLoad`       | `(ctx: PluginContext) => void \| Promise<void>`         | Must finish within 5 s, or the load fails.                                                |
| `onUnload`     | `() => void \| Promise<void>`                           | Must finish within 1 s.                                                                   |
| `onExpand`     | `() => void`                                            | The notch opened on this plugin's page.                                                   |
| `onCollapse`   | `() => void`                                            | It closed.                                                                                |

A `SlotComponent` is a function with no props that returns JSX. A slot renders one root node or nothing; several roots are an error, so wrap them in a `Stack`.

`PluginContext`, passed to `onLoad`:

| Field                             | Meaning                                                                                                               |
| --------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| `plugin`                          | `{ id, version }` from the manifest.                                                                                  |
| `sdkVersion`                      | The SDK bundled into the plugin.                                                                                      |
| `hostVersion`                     | The notcho app (or simulator) running it.                                                                             |
| `platform`                        | The OS the plugin runs as: `"macos"`, `"windows"`, `"linux"`, or one a newer notcho added: handle the others too.     |
| `environment`                     | What runs it: `"app"`, `"simulator"`, `"test"`, or one a newer notcho added.                                          |
| `isMacOS`, `isWindows`, `isLinux` | Whether `platform` is that OS. All three are false on an OS this SDK doesn't know.                                    |
| `isSimulator`, `isTest`           | Whether the simulator (emulating `platform`) or a test runs the plugin.                                               |
| `preferences`                     | The user's `Preferences` as they are now (below); read-only.                                                          |
| `supports(feature)`               | Feature detection, e.g. `component.Pressable` or `prop.Text.marquee`. Ask for a feature rather than compare versions. |

Use `supports(feature)` for what the host can do, and the platform checks for an OS's conventions: labels ("Finder" or "File Explorer"), shortcuts (⌘ or Ctrl) and look. `usePlatform()` gives components the same checks. In the simulator, pick the OS to emulate under Emulated OS; in tests, pass `render(plugin, { platform })`.

```tsx
import { definePlugin, Text } from "@notcho/sdk";

export default definePlugin({
  expanded: () => <Text>Ready</Text>,
  onLoad(ctx) {
    console.log(`${ctx.plugin.id} ${ctx.plugin.version} on ${ctx.platform}${ctx.isSimulator ? " (simulated)" : ""}`);
  },
});
```

`mode` is the mode the plugin was built in (`"development"` under `notcho dev` and `notcho test`, `"production"` by default for `notcho build`), and `isDevelopment` whether that is `"development"`; see [Environments and flavors](environments.md), which also covers `process.env.NOTCHO_PUBLIC_*` variables.

Also exported: the types `Plugin` (what `definePlugin` returns), `PluginContext`, `PlatformInfo` and `PluginDefinition`, and `ABI_VERSION`, the bridge ABI this SDK speaks. `notcho build` writes it into the manifest's `build.abi`; the host refuses a plugin whose ABI it doesn't support.

## JSX and elements

- Built-in components (`Stack`, `Text`, …) are exported as names to use in JSX. [Components](components.md) lists them and their props.
- Your own components are functions that take props and return JSX. `FunctionComponent<P>` is their type.
- `Fragment` (`<>…</>`) groups children without adding a node.
- `null`, `undefined` and booleans render nothing, so `{done && <Icon name="check" />}` works. Nested arrays are flattened.
- `Text` takes strings only. A number child is an error: write `{String(n)}`, or use a [`format`](#format).
- Text outside a `Text` is an error naming the component it was in.
- A function prop (`onPress`, `onChange`, …) becomes a handler. Handlers run with a 1 s user-gesture window, which unlocks the clipboard and `openUrl`.

Types: `Element`, `Child` (anything a component may return), `FunctionComponent`, `ComponentProps<"Button">` and `ComponentPropsMap` (the JSX props of each built-in), `TextChild` (what `Text` takes as children).

## Hooks

The same rules as React: call hooks at the top of a component, in the same order every render. The template's Biome config checks this.

| Hook                                     | What it does                                                                                                                       |
| ---------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------- |
| `useState(initial)`                      | State that survives re-renders. Setting the same value (`Object.is`) does nothing.                                                 |
| `useEffect(effect, deps?)`               | Runs after the render when `deps` change (every render without `deps`). Return a cleanup.                                          |
| `useRef(initial)`                        | A `{ current }` box that survives re-renders without causing them.                                                                 |
| `useMemo(compute, deps)`                 | The value `compute` returns, recomputed when `deps` change.                                                                        |
| `useCallback(callback, deps)`            | The same function until `deps` change.                                                                                             |
| `useReducer(reducer, initialArg, init?)` | `[state, dispatch]`: `dispatch(action)` sets the state to `reducer(state, action)`. Starts as `init(initialArg)`, or `initialArg`. |
| `useContext(context)`                    | The value of the nearest `context.Provider` above, else the context's default.                                                     |
| `useStore(store)`                        | A store's value; re-renders when it changes.                                                                                       |
| `useNotchState()`                        | `"hidden"`, `"compact"`, `"peek"` or `"expanded"`.                                                                                 |
| `useDisplay()`                           | `Display`: `{ width, height, scale, hasNotch }` of the plugin's screen.                                                            |
| `usePermissions()`                       | The permissions the manifest declares that the user granted. Changes when the user edits Settings.                                 |
| `usePlatform()`                          | `PlatformInfo`: `platform`, `environment` and the checks `isMacOS`, `isWindows`, `isLinux`, `isSimulator`, `isTest`.               |
| `usePreferences()`                       | `Preferences`: the user's `languages`, `layoutDirection`, `reduceMotion`, `increaseContrast`, `colorScheme`. Changes re-render.    |

`Preferences` are read-only; the user sets them in the OS, and a change re-renders what reads them without remounting anything:

| Field              | Meaning                                                                                              |
| ------------------ | ---------------------------------------------------------------------------------------------------- |
| `languages`        | The user's languages, BCP 47 tags such as `"fr-CA"`, the first preferred first.                      |
| `layoutDirection`  | `"ltr"` or `"rtl"`, from the first language. Rows already mirror in right-to-left; read it for more. |
| `reduceMotion`     | Prefer fades to movement.                                                                            |
| `increaseContrast` | Prefer stronger colours and borders.                                                                 |
| `colorScheme`      | `"light"` or `"dark"`: the system's mode. The notch itself is always dark.                           |

In the simulator, set them with Reduce Motion, Increase Contrast, Appearance, Languages and Right to left; in tests, pass `render(plugin, { preferences })` or call `rendered.setPreferences(...)`.

`Deps` is the type of a dependency list.

```tsx
import { Stack, Text, useEffect, useState } from "@notcho/sdk";

export function Seconds() {
  const [seconds, setSeconds] = useState(0);
  useEffect(() => {
    const tick = setInterval(() => setSeconds((s) => s + 1), 1000);
    return () => clearInterval(tick);
  }, []);
  return (
    <Stack padding={16}>
      <Text>{`${seconds} s`}</Text>
    </Stack>
  );
}
```

### Skipping renders with `memo`

A state change renders its component and everything that component renders. `memo(Component, areEqual?)` returns a component that skips that render when its props are unchanged (each prop by `Object.is`, or your `areEqual(before, after)` returning `true`), keeping the nodes it drew last time. It still renders when its own state or a store it reads changes, and when a context value above it changes; a component inside it whose state changed renders on its own. Effects of a skipped component don't run. Like React's `memo`, it pays off for a large list whose rows rarely change: pass rows stable props (`useCallback` for handlers), since a new function or object each render counts as a change.

```tsx
import { memo, Stack, Text, useState } from "@notcho/sdk";

const Row = memo(({ label }: { label: string }) => <Text value={label} />);

export function Rows({ items }: { items: string[] }) {
  const [picked, setPicked] = useState(0);
  return (
    <Stack>
      {items.map((item, i) => (
        <Row key={item} label={i === picked ? `> ${item}` : item} />
      ))}
    </Stack>
  );
}
```

### Context and reducers

`createContext(defaultValue)` makes a `Context<T>`. Its `Provider` gives a `value` to every `useContext(context)` below it; the nearest provider wins, and with none above, `useContext` returns `defaultValue`. When the provider's value changes, its consumers render with the new one. Each slot has its own root, so a provider in `expanded` does not reach `compact`; share state across slots with a store.

`useReducer` keeps state that actions change. `dispatch` is the same function every render, uses the latest render's reducer, does nothing when the reducer returns the same state (`Object.is`) or after unmount, and is an error while a component renders, like setting state.

```tsx
import { Button, createContext, Stack, Text, useContext, useReducer } from "@notcho/sdk";

const Accent = createContext("gray");

function Label() {
  return <Text>{`accent ${useContext(Accent)}`}</Text>;
}

export function Picker() {
  const [accent, pick] = useReducer((current: string, next: string) => next, "blue");
  return (
    <Accent.Provider value={accent}>
      <Stack padding={16}>
        <Button label="Red" onPress={() => pick("red")} />
        <Label />
      </Stack>
    </Accent.Provider>
  );
}
```

State updates are batched: every slot asked to re-render in one task renders once, in one frame. Setting state while a component renders is an error. An effect may set state, but more than 50 re-renders in a row is an error.

## Stores

A store holds state outside components, so slots can share it.

- `store(initial, { key? })` returns a `Store<T>`: `get()`, `set(value | (current) => next)` and `subscribe(listener)`, which returns the unsubscribe function. A `key` lets hot reload keep the value; two stores with the same key throw.
- `persistedStore(key, initial)` is a store saved in the plugin's storage. It needs the `storage` permission. It starts from the stored value, else `initial`. A value storage refuses (not JSON, over quota) throws on `set` and leaves the store unchanged. You can create it at the top of a module, but don't read it before the plugin loads.

```tsx
import { Button, persistedStore, useStore } from "@notcho/sdk";

const count = persistedStore("count", 0);

export function Counter() {
  const value = useStore(count);
  return <Button label={`Pressed ${value} times`} onPress={() => count.set((n) => n + 1)} />;
}
```

## Translations

Put the text a plugin shows in `locales/en.json`, a JSON object of messages by id, and show it with `t(id, args?)`. Add `locales/<language>.json` (`fr.json`, `pt-BR.json`) with the same ids to translate it:

```json
{
  "greeting": "Hello, {name}",
  "files": "{count, plural, =0 {No files} one {# file} other {# files}}"
}
```

```tsx
import { Text, t } from "@notcho/sdk";

export const Files = ({ count }: { count: number }) => <Text value={t("files", { count })} />;
```

- `{name}` puts an argument in. `{count, plural, …}` picks a branch: `=0` (an exact number) first, then the number's category in the language (`zero`, `one`, `two`, `few`, `many`), then `other`, which every plural needs. `#` is the number. A message can't show `{` or `}`.
- `t` reads the first of the user's languages you have a catalog for (`fr-CA` reads `fr.json`), then the manifest's `defaultLocale`, then `en`, for each id. An id no catalog has shows as the id, with a warning in the simulator and tests.
- The host works out plural categories: the sandbox has no `Intl`.
- When the user's languages change, every slot re-renders in the new ones. A right-to-left language flips the layout (`usePreferences().layoutDirection`).
- `notcho validate` fails an id or an argument `locales/en.json` (or your `defaultLocale`'s catalog) lacks, and a catalog or message that doesn't parse; it warns on an id another catalog lacks. `notcho pack` packs `locales/`; the catalogs count toward the package's size.
- Try a language in the simulator under Languages, or in tests with `render(plugin, { preferences: { languages: ["fr"] } })`.

## Host APIs

All durations are milliseconds and all dates are epoch milliseconds. [Presentation](presentation.md) explains what the `notch.*` calls may and may not do. Every call returns a promise. Sizes and appearance are clamped by the host, not refused.

| API                             | Permission        | Notes                                                                              |
| ------------------------------- | ----------------- | ---------------------------------------------------------------------------------- |
| `notch.setActive(active)`       | —                 | Ask to own the notch, or give it up.                                               |
| `notch.expand({ duration? })`   | `notch.alert`     | Expands without user action. Resolves `true` when it was shown.                    |
| `notch.collapse()`              | —                 | Only when this plugin's page is visible.                                           |
| `notch.setExpandedSize(size)`   | —                 | A preset or `{ width, height }`. Anything else throws a `TypeError`.               |
| `notch.setCompactSize(size)`    | —                 | A preset or `{ width }`.                                                           |
| `notch.setAppearance(partial)`  | —                 | Merged over the current appearance, animated.                                      |
| `storage.get(key)`              | `storage`         | Synchronous. `undefined` when there is no value.                                   |
| `storage.set(key, value)`       | `storage`         | Synchronous. Stores a JSON copy.                                                   |
| `storage.delete(key)`, `keys()` | `storage`         | Synchronous.                                                                       |
| `fetch(input, init)`            | `network`         | Only hosts listed in `network.hosts`. See [Permissions](permissions.md).           |
| `clipboard.readText()`          | `clipboard.read`  | Needs a user gesture. `""` when the clipboard has no text.                         |
| `clipboard.writeText(text)`     | `clipboard.write` | Needs a user gesture.                                                              |
| `openUrl(url)`                  | `openUrl`         | Needs a user gesture. `https:` URLs, and `mailto:` with only `subject` and `body`. |

"Needs a user gesture" means the call must start within 1 s of a handler (`onPress`, `onChange`, …) running.

```tsx
import { Button, clipboard, openUrl, Stack } from "@notcho/sdk";

export function Links() {
  return (
    <Stack direction="row" spacing={8}>
      <Button label="Docs" onPress={() => void openUrl("https://notchonotcho.dev")} />
      <Button label="Copy" onPress={() => void clipboard.writeText("Hello")} />
    </Stack>
  );
}
```

Before it sends a call, the SDK throws a `TypeError` for arguments JSON would change (`NaN`, infinities, functions, symbols, `undefined`).

### Storage

- The whole store is loaded before `onLoad`, so reads are synchronous. Writes update it at once; the host saves them to disk shortly after and always on unload.
- Keys are 1–256 characters. Another key throws a `TypeError`.
- Values must be JSON: no functions, cycles, `BigInt`, `NaN` or top-level `undefined`.
- The quota is 5 MiB (5,242,880 bytes). An entry counts the UTF-8 bytes of its key plus its value as JSON. Going over throws `StorageQuotaError` and stores nothing.
- One value is also limited by the 4 MB call size below, so a single value over about 4 MB is refused even under the quota.

### `format`

The sandbox has no `Intl`. To show a formatted number or date, give `Text` a `format`; the host formats it in the user's locale when it draws.

- `format.number(value, options?)`: `options` is `NumberOptions`: `style` (`"decimal"`, `"percent"`, `"currency"`), `currency` (an ISO 4217 code, with the `currency` style), `minimumFractionDigits`, `maximumFractionDigits` (0–20), `notation` (`"standard"`, `"compact"`).
- `format.date(date, options?)`: a `Date` or epoch ms. `options` is `DateOptions`: `dateStyle` and `timeStyle`, each `"full"`, `"long"`, `"medium"` or `"short"`.
- `format.relative(value, unit)`: `value` units from now, e.g. `-3, "day"` is "3 days ago". It doesn't update; `DateText` does.

A non-finite number or an invalid date throws a `RangeError`.

```tsx
import { format, Stack, Text } from "@notcho/sdk";

export function Stats() {
  return (
    <Stack>
      <Text format={format.number(0.42, { style: "percent" })} />
      <Text format={format.number(9.99, { style: "currency", currency: "EUR" })} />
      <Text format={format.date(Date.now(), { timeStyle: "short" })} />
      <Text format={format.relative(-3, "day")} />
    </Stack>
  );
}
```

## Errors

Host APIs throw or reject with these classes, all exported, so you can test with `instanceof`:

| Error                        | When                                                                                          |
| ---------------------------- | --------------------------------------------------------------------------------------------- |
| `PermissionNotDeclaredError` | The manifest doesn't list the permission. Thrown **synchronously** (`fetch` rejects instead). |
| `PermissionDeniedError`      | The user didn't grant it, or took it back in Settings.                                        |
| `GestureRequiredError`       | A gesture-gated API was called more than 1 s after a handler started.                         |
| `NetworkBlockedError`        | The host isn't in `network.hosts`, or resolves to a private or local address.                 |
| `StorageQuotaError`          | The write would put storage over its quota.                                                   |

An invalid call (a bad storage key, a URL `openUrl` won't open) is a `TypeError`. Going over a limit below is a `RangeError` or a `TypeError`.

```tsx
import { Button, clipboard, PermissionDeniedError, useState } from "@notcho/sdk";

export function Paste() {
  const [text, setText] = useState("Paste");
  const paste = async () => {
    try {
      setText(await clipboard.readText());
    } catch (error) {
      setText(error instanceof PermissionDeniedError ? "Allow clipboard in Settings" : "Couldn't paste");
    }
  };
  return <Button label={text} onPress={paste} />;
}
```

## Sandbox globals

A plugin runs in its own QuickJS sandbox. It has exactly: the ES2023 built-ins, the SDK, `console` (`debug`, `log`, `info`, `warn`, `error`), `setTimeout`, `setInterval`, `clearTimeout`, `clearInterval`, `queueMicrotask`, `fetch`, `Headers`, `Request`, `Response`, `AbortController`, `AbortSignal`, `URL`, `URLSearchParams`, `TextEncoder`, `TextDecoder`, `atob`, `btoa`, `structuredClone`, `crypto.getRandomValues`, `crypto.randomUUID` and `performance.now`.

It doesn't have `Intl`, the DOM, Node or Bun APIs, `eval`, `new Function` or dynamic `import`. The template's `tsconfig.src.json` leaves them out, so using one fails to compile.

Differences from the web:

- `fetch`, `Request` and `Response` read bodies whole: a body is a string, an `ArrayBuffer`, a view of one or `URLSearchParams`. No streams, `Blob` or `FormData`. `fetch` always rejects rather than throws.
- Where the web throws a `DOMException`, the sandbox throws an `Error` with the same `name` (`AbortError`, `TimeoutError`, …).
- `TextDecoder` decodes UTF-8 only. `crypto.getRandomValues` fills at most 65,536 bytes.
- `performance.now()` counts whole milliseconds since the plugin started, including time the Mac slept. Unlike `Date.now()`, it doesn't jump when the user or the network sets the clock, so comparing the two tells a clock change from time passing.

## Limits

A plugin meets these limits. Going over most of them fails only the call or frame that did; the CPU limit can suspend the plugin.

| Limit                        | Value                                                                                                                         |
| ---------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| CPU per job                  | 50 ms, including the microtasks it triggers. Over it, the job is interrupted.                                                 |
| CPU on average               | 500 ms a second, from a 1 s bank. A plugin in debt has its jobs refused.                                                      |
| Interrupts                   | 3 within a minute suspend the plugin.                                                                                         |
| Memory                       | 64 MB heap. Running out is a crash.                                                                                           |
| Frame                        | 256 KB of JSON, 2,000 nodes, 32 levels deep, 4 KB per string prop. Over it, the frame is refused and the last good one stays. |
| Frames a second              | 60. Extra frames are merged into the latest.                                                                                  |
| A call's arguments or answer | 4 MB of JSON each.                                                                                                            |
| Calls waiting for a reply    | 256 at once, with 16 MB of arguments together. One more throws a `RangeError`.                                                |
| Fetches                      | 4 in flight and 64 waiting.                                                                                                   |
| Images                       | 8 of a plugin's images fetched at once; they use at most 4 of the 64 waiting places.                                          |
| Timers                       | 100 live. The 101st throws a `RangeError`. Intervals are at least 16 ms.                                                      |
| Storage                      | 5 MiB quota; keys 1–256 characters.                                                                                           |
| Console                      | 100 lines a second; each line cut at 8 KB.                                                                                    |
| `onLoad` / `onUnload`        | 5 s / 1 s.                                                                                                                    |

A plugin that crashes restarts after 1 s, 5 s, then 30 s. After 3 crashes in 5 minutes it is disabled until the user re-enables it. Other plugins carry on.
