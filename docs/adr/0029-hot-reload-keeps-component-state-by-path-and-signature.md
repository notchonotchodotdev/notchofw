# 0029. Hot reload keeps component state by path and signature

- **Status:** Accepted
- **Date:** 2026-12-25
- **Ticket:** NOT-492 (T-1225)

## Context

A save in `notcho dev` rebuilds the plugin and reloads it into a new sandbox (spec §16). Keyed stores survived: the old copy's `onUnload` answers their values, and the core hands them to the next copy's load info as `stores`, only for side-loaded (dev) plugins (§11.4). Everything else reset: `useState`, `useReducer`, `useRef`, the page a panel showed. Developers expect React Fast Refresh and Flutter's `r`: a save keeps the state of every component whose code didn't change its hooks, and an explicit restart (`R`) starts afresh. The sandbox has no module system to patch in place, so each reload is a new bundle in a new sandbox; whatever survives has to travel as JSON through the core.

## Decision

We will carry the components' hook state beside the keyed stores, in the same `stores` map, under the reserved key `$notcho.hot` (`store()` refuses keys starting with `$notcho.`). The format is

```json
{
  "v": 1,
  "components": {
    "expanded/App/Stack#/Counter#1.": {
      "signature": "6USZH2wVazU=|",
      "hooks": [{ "kind": "useState", "value": 3 }, { "kind": "useEffect" }, { "kind": "useRef", "undefined": true }]
    }
  }
}
```

- **Path.** Each mounted element has a path: the slot and root component's name (`expanded/App`), then for each descendant its name and the reconciler's identity among its siblings: `.key` for a keyed child, else `#` and its position (holes counted, §11.8). Only components with a hook whose state is kept are saved.
- **Signature.** `notcho dev` builds with Bun's React Fast Refresh transform (`--react-fast-refresh`) and a banner that defines `$RefreshSig$` and `$RefreshReg$` (`REFRESH_BANNER` in `@notcho/sdk/sandbox-lib`): Bun hashes each component's hook calls, and the banner leaves `{ key, forceReset, getCustomHooks }` on the function. The signature is the key plus each custom hook's signature; `forceReset` or a custom hook that can't be read gives one that never matches. A build without the transform (`notcho build`) gives `""`.
- **Kept hooks.** `useState` and `useReducer` keep their state and `useRef` its `current`, when JSON holds it unchanged: `null`, booleans, finite numbers, strings, and arrays and plain objects of them (`undefined` is a flag). Anything else (a function, a class instance, a `Map`, a `BigInt`, a cycle) is left out with a `console.warn`, so that hook starts from its initial value. `useMemo`, `useCallback` and `useContext` recompute; effects run again, as on any mount.
- **Restore.** The new copy's first render of each slot restores a component whose path and signature both match, hook by hook where the kind at each position matches. A component whose signature changed starts afresh, and so do its descendants. A saved component with no counterpart is ignored, and one mounted after the first render is new. If restoring makes the first render throw, the SDK unmounts everything, warns, and renders afresh, as a hot restart would; keyed stores keep their values.
- **Hot restart.** `dev.load` takes `restart: true`, and the simulator sends `dev.reload { restart }` (Hot reload and Hot restart buttons). A restart marks the plugin in the core's lifecycle (`start_fresh`), so its next load gets no `stores`: keyed stores and hook state start afresh, persisted storage stays. `notcho dev` sends a restart for `R` and a plain reload for `r` and saves; `--app` passes `restart` to notcho.app's developer connection the same way.

## Alternatives considered

- **A new load-info field for the hook state.** Cleaner on the wire, but a protocol and core change for what is the SDK's own business; the `stores` map is already the SDK's opaque channel from one copy to the next, and the core already limits it to dev loads.
- **Signatures from `Function.prototype.toString`.** QuickJS may not keep sources, the text includes every edit (so any change would reset), and it costs nothing less than the bundler's hash.
- **Match by component name only.** Two instances of one component in a list would share state; the path keeps keyed children with their own.
- **Keep every hook, functions included.** A function can't cross into a new sandbox, and a class instance would come back as a plain object without its methods.

## Consequences

- `notcho dev` builds carry the Fast Refresh calls and banner; `notcho build` and `notcho pack` don't.
- The notch's own state is the core's: a reload takes the plugin off the stage and back (§9), so an open panel showing its page doesn't stay on it. Keeping it needs the presentation manager to treat a dev reload as one plugin; that is out of this decision (NOT-493 did it: §9.5).
- Spec §11.4, §14.2, §16 and §18 describe the format, the messages and the keys; docs/developing.md describes them for plugin authors.
