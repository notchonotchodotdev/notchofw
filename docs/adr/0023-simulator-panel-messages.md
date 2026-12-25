# 0023. The simulator's panels get messages of their own

- **Status:** Accepted
- **Date:** 2026-12-25
- **Ticket:** NOT-305 (T-1106a)

## Context

Spec §16 lists panels the simulator shows beside the notch: arbitration, a storage editor, permission toggles and a network log. Each needs data the devserver didn't send the tab (grants, storage, fetch exchanges, why an alert or the compact slots went where they did), and two of them change the core (a grant, a stored value). §14.2 had no message for any of it. The simulator talks to the dev host's devserver only; the Mac host never shows these panels.

## Decision

We will give each panel the smallest pair of §14.2 messages it needs, one panel at a time, and source each from the side that already knows the data:

- What the dev host can read off the `Driver` (a plugin's manifest and grants) it sends itself, as it already sends `plugin.loaded`. The core gains no host port for it.
- What only the core sees as it happens (fetch exchanges, alert decisions) will reach the devserver through an optional method on an existing port with a default that does nothing, as `Presenter::image` does, so the Mac host and the test host need no change.
- A change the tab asks for (a toggle, an edit) is a message the devserver hands to a closure the dev host gives it, as `settings.set` is, which runs it on the core's actor. A devserver without the closure answers it `unserved-type`.
- The devserver keeps the latest of each plugin's panel data for a tab that connects later, and drops it when the plugin unloads, as it does a plugin's trees.

The permission toggles are the first: `plugin.permissions` `{ plugin, declared, granted }` goes to the tab when a plugin joins the stage and after each toggle; `permission.set` `{ plugin, granted }` grants a running plugin exactly what it lists of what it declares. The core's rules for a revoked grant apply unchanged (§13.1: a call that passed runs to the end; the plugin hears `onPermissionsChange`). Each load of a side-loaded plugin grants everything it declares again (§16), so a toggle lasts until the next save.

## Alternatives considered

- **One `inspector` message with everything.** Every panel would change one payload, and the tab would get every plugin's storage and fetch log at every change, however small.
- **A new host port for the panels.** Every host (Mac, test host, dev host) would implement it, and the FFI would carry it, for data only the simulator shows.
- **Toggles that survive a reload.** The dev host would keep grants apart from what the manifest declares, so a newly declared permission would need its own rule; the simulator's auto-grant (§13.4) already says what a load grants.

## Consequences

- §14.2 gains `plugin.permissions` and `permission.set`; §16's permission toggles are done. The arbitration, storage and network panels follow the same rules in their own commits.
- The network log is the first panel fed by the core: `Presenter::exchange` (a default that does nothing) carries each settled or refused `fetch` as `network.exchange`. It is a log, like the console, so the devserver keeps none of it for a tab that connects later.
- The arbitration panel is fed by the core too, through `Presenter::arbitration`, but only from a driver asked to arbitrate (`Driver::arbitrate`, which the dev host calls): the Mac host and the test host never pay for a snapshot per input, and their tests see no extra host calls. The snapshot (`arbitration`) goes only when it changed, and the devserver keeps the latest.
- The storage editor is not done: the plugin's sandbox holds its own snapshot of the store (§11.5), so a value the panel writes in the core would not reach a running plugin. Showing it needs either an SDK ABI change (a bridge message that updates the snapshot, §11.7) or restarting the plugin after each edit; that choice is left to the maintainers.
- The `Driver` exposes `granted(plugin)`.
