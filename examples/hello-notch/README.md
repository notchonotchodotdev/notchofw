# hello-notch

The smallest notcho plugin worth copying. It says hello, shows the time, and has one button that pins the clock beside the notch.

It shows the three things every plugin does:

- **Slots.** The `expanded` panel the notch opens into, and the two `compact` slots either side of the notch.
- **State.** A `store` that both slots read, changed by a `Button`.
- **A test.** `src/index.test.tsx` runs the plugin in the real core and sandbox with `@notcho/test`.

## Run it

Set up the repository first ([Getting started](../../docs/getting-started.md), steps 1 and 2), then:

```bash
cd examples/hello-notch
bun run dev       # the simulator: hover or click the notch to open it
bun run test      # the tests, against the real core
bun run build     # type-check, bundle to dist/ and validate
bun run pack      # dev.notcho.examples.hello-notch-1.0.0.notchoplugin
```

Open the `.notchoplugin` with notcho.app to install it.

## Walk through `src/index.tsx`

```tsx
const pinned = store(false);
```

A store holds a value outside any component. The compact and expanded slots are separate components, so state they share lives in a store, and `useStore(pinned)` re-renders whichever reads it.

```tsx
function Expanded() {
  const isPinned = useStore(pinned);
  const togglePin = () => {
    pinned.set(!isPinned);
    void notch.setActive(!isPinned);
  };
  …
}
```

The panel: a headline, a `DateText` and a `Button`. `DateText style="clock"` is drawn and ticked by the host, so the plugin never re-renders to keep time. The button flips the store and calls `notch.setActive`: an active plugin owns the compact slots, so the clock stays beside the notch when the panel closes. Unpinning gives them back.

```tsx
export default definePlugin({
  compact: { leading: () => <Icon name="sun" color="yellow" />, trailing: () => <DateText style="clock" /> },
  expanded: Expanded,
});
```

`definePlugin` names a component per slot. Keep the compact ones to a glyph or a few characters: they are clipped to the notch's height.

## Walk through `src/index.test.tsx`

`render(plugin)` builds the plugin, loads it into the test host and returns what it drew. `expand()` opens the notch, `press()` presses a button, and both wait until the plugin has re-rendered. `getByText` finds a `Text` or a `Button` by its text; `getTree(slot)` returns a slot's whole tree, which is how the test checks the `DateText`s, since the host formats their text. `rendered.visible.compact` names the plugin that owns the compact slots, so the test checks that pinning the clock makes it hello-notch, and unpinning leaves nobody. Every test ends by checking `rendered.errors` is empty and unmounting.

## The manifest

`notcho.json` names the plugin and asks for no permissions: `notch.setActive` needs none. `engines.notcho` is `^1.0.0`, the range a new project gets, which any notcho 1.x runs.

## Make it yours

Copy the folder, change `id` in `notcho.json` to a domain of yours and `name` in `package.json`, and run `bun install` in the repository. Or start from a template: `bun packages/create-notcho-app/src/bin.ts examples/my-plugin`.
