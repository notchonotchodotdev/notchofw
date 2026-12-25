# Presentation

Several plugins share one notch. This page explains where a plugin's UI shows up, which plugin gets the notch and why, how alerts work, and what the user controls. The design is in the [specification](../spec.md), §8 (the notch state machine) and §9 (the presentation manager).

The short version: a plugin asks, and the core decides. A plugin never sets the notch's state. It makes requests the core may refuse.

## Slots

A plugin draws into up to three slots:

| Slot              | Where                          | Size                                                  |
| ----------------- | ------------------------------ | ----------------------------------------------------- |
| `compactLeading`  | Left of the notch              | The notch's height × the plugin's `compactSize` width |
| `compactTrailing` | Right of the notch             | The same                                              |
| `expanded`        | The panel the notch opens into | The plugin's `expandedSize`                           |

```tsx
import { definePlugin, Icon, Text } from "@notcho/sdk";

export default definePlugin({
  compact: {
    leading: () => <Icon name="timer" />,
    trailing: () => <Text>12:00</Text>,
  },
  expanded: () => <Text style="title">Focus</Text>,
  compactSize: "small",
  expandedSize: "medium",
});
```

The sizes are presets or your own, in points. Custom sizes are clamped to the range:

| Size       | `compactSize` (each slot's width) | `expandedSize` (width × height)            |
| ---------- | --------------------------------- | ------------------------------------------ |
| `"small"`  | 48                                | 360 × 100                                  |
| `"medium"` | 80 (default)                      | 480 × 200 (default)                        |
| `"large"`  | 120                               | 640 × 360                                  |
| custom     | `{ width }`, 24–120               | `{ width, height }`, 200 × 60 to 640 × 360 |

The user's **compact width** setting (default 120 pt) caps every plugin's compact width. Content wider than its slot is cut off, so keep compact content short.

On a display without a notch, notcho draws an island of 200 × 32 pt at the top centre, with the same slots.

### Only visible slots are mounted

A slot's component is mounted only while its slot is on screen (spec §9.5). Its effects start on mount and clean up on unmount.

- At rest and on hover (`compact` and `peek`), the notch shows the compact owner's two compact slots.
- While the panel opens, is open and closes, it shows only the visible page's `expanded` slot.
- Hidden (asleep, locked, or a full-screen app), it shows nothing, so everything unmounts.

So don't keep long-running work, like a timer's tick, inside a slot. Put it in `onLoad` and a store, and let the slots read the store.

`onExpand` runs when your page becomes visible, and `onCollapse` when it stops being visible.

## Pages

The expanded panel holds **pages**: one for each enabled plugin that has an `expanded` component (spec §9.2).

- Active plugins come first, by priority. Inactive ones follow in the user's order.
- The panel opens on the compact owner's page, or else the first page.
- The user turns pages with the arrow keys (once the panel has keyboard focus) or a horizontal two-finger swipe on macOS. Page dots aren't in yet.
- With no pages at all, hovering and clicking do nothing beyond the slight hover growth.

## Who gets the notch

### Active plugins

A plugin is **active** when either:

- its manifest has `"presentation": "persistent"`, so it is always active, or
- it has called `notch.setActive(true)` and not `notch.setActive(false)` since.

```tsx
import { notch } from "@notcho/sdk";

// A timer claims the compact slots while it runs, and gives them back when it stops.
await notch.setActive(true);
// …
await notch.setActive(false);
```

`setActive` is rate limited to 10 changes a second per plugin (spec §9.3). Only calls that change the state count. Past the limit, the latest call waits until the oldest change is a second old, then applies; earlier waiting calls are dropped. Calls from a persistent plugin change nothing.

### Priority

The active plugin with the highest priority owns the compact slots. Priority comes from the manifest's `category`, unless the user has ordered the plugins in Settings:

| Category   | Priority |
| ---------- | -------- |
| `alert`    | 90       |
| `media`    | 50       |
| `progress` | 40       |
| `widget`   | 20       |
| `ambient`  | 10       |

1. Plugins the user ordered come first, in the user's order.
2. The rest follow by category.
3. On a tie, the most recently activated wins, then the plugin id, so the order is always complete.

A plugin can't set a number. If no plugin is active, nothing is drawn beside the notch and the menu bar under it stays clickable.

## Expanding and collapsing

The core runs one state machine per notch (spec §8). Its public states are what `useNotchState()` returns: `hidden`, `compact`, `peek` and `expanded`.

**It opens** when:

- the pointer rests over the notch for 150 ms, or the user clicks it;
- the user presses the hotkey (default ⌃⌥N), which also gives the panel keyboard focus and works over full-screen apps;
- an alert is shown (below).

Opening needs at least one page.

**It closes** when:

- the pointer stays outside an unfocused panel for 400 ms;
- the user presses Esc (only while the panel has keyboard focus), clicks outside it, or presses the hotkey again;
- the panel loses keyboard focus;
- the visible plugin calls `notch.collapse()`. Only the plugin whose page is showing can do this;
- an alert's time runs out and the pointer is outside.

Hovering a panel doesn't take keyboard focus from the user's app. Clicking inside it does.

Sleep, screen lock and a full-screen app (with **Hide in full screen** on, the default) hide the notch at once, with no animation. If the visible plugin crashes, unloads or is disabled, the panel moves to the next page, or collapses if none is left.

Only `notch.alert` lets a plugin open the notch by itself.

## Alerts

With the `notch.alert` permission, `notch.expand({ duration })` asks to open the plugin's page without the user doing anything (spec §9.4). It returns a promise that resolves `true` when the alert is shown and `false` when it is refused or expires.

```tsx
import { notch } from "@notcho/sdk";

const shown = await notch.expand({ duration: 5_000 });
if (!shown) {
  // Refused, or it waited 60 s without a turn. Don't retry in a loop: you get one alert per 30 s.
}
```

Without the granted permission, the promise rejects with `PermissionDeniedError`. A plugin in the `alert` category must declare `notch.alert`.

### The rules

- **Duration.** Default 4,000 ms, at most 8,000 ms. A duration left out, not positive or not a number takes the default; a longer one is cut to 8,000. The time includes the opening animation.
- **Rate.** At most one alert per plugin per 30 s, counted from each accepted request. Extra requests resolve `false` at once.
- **A page.** A plugin with no `expanded` slot can't alert.
- **Priority.** When the panel is closed, the alert shows only if the plugin's priority is at least the compact owner's. Otherwise it resolves `false`. Here priority is the user's order, then the category, with no tie-breaks.
- **The user comes first.** A hover, click or hotkey in the same moment as an alert keeps the notch for the user. Hovering an alert panel turns it into a normal, user-opened panel.
- **VoiceOver** announces every alert.

### The queue

If the notch is busy, the alert waits instead of being refused. That is when the panel is open (by the user or another alert), opening or closing, hidden (asleep, locked, full screen), or the user's pointer is over the notch.

- Each plugin has at most one alert waiting. A second request while one waits resolves `false`.
- A waiting alert lives 60 s. Then it resolves `false`.
- It also resolves `false` if the plugin unloads, or the user revokes `notch.alert` while it waits. An alert already showing when the grant is revoked finishes.
- When the panel closes, the highest-priority waiting alert shows. The rest keep waiting.

The core records a reason for every refusal and every wait: not loaded, no page, under 30 s since the last, already queued, expired, revoked, or below the compact owner (named). In tests, the handle's `alerts` and the `toHaveAlerted` matcher show each alert a plugin asked for, shown or not. See [Testing plugins](testing.md).

## What the user controls

The user always has the last word. A plugin can't change any of these.

In **Settings → General**:

- **Display**: the built-in display (default), the main display, a specific one, or all displays.
- **Hotkey**: the key that opens and closes the panel.
- **Compact width**: caps every plugin's compact slots, from 24 to 120 pt.
- **Hide in full screen** (on by default) and **Hide from screen sharing**.
- **Notch look**: your own position (on displays without a notch) and background colour, used where the plugin that owns the notch sets none.

In **Settings → Plugins**, for each plugin:

- **Enable or disable** it. The menu bar has the same toggles.
- **Permissions**: grant or revoke each one at any time. See [Permissions](permissions.md).
- **Priority**: drag plugins to reorder them. This order beats the category.
- **Uninstall**, and **Re-enable** a plugin that crashes disabled.

In **System Settings** on the Mac:

- **Reduce Motion** replaces every spring with a 150 ms cross-fade.
- **Increase Contrast** draws the notch's content in high contrast.

## Look and feel

The plugin that owns the notch can set its look: corner radii, position on displays without a notch, background, border, shadow and spring. Use `appearance` in the definition or `notch.setAppearance(partial)` at run time. Every field is optional and clamped to its range. The order is: the owner's look, then the user's, then the built-in default. A plugin that isn't the owner keeps its look until it becomes the owner. Spec §9.1 has every field and range.

## See also

- [SDK](sdk.md): `notch.*`, `useNotchState` and the lifecycle hooks.
- [Manifest](manifest.md): `category` and `presentation`.
- [Permissions](permissions.md): `notch.alert`.
