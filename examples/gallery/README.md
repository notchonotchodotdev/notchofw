# Gallery

Every built-in component and every [`@notcho/ui`](../../docs/ui.md) component, in each variant and slot, in the dark theme and a custom one. Use it to see what the components look like in the simulator, and to check a change to a component or a renderer.

## Open it

Set up the repository first ([Getting started](../../docs/getting-started.md), steps 1 and 2), then:

```bash
cd examples/gallery
bun run dev       # the simulator: click the notch to open the gallery
bun run test      # every page in both themes, against the real core
```

## What it shows

- **Beside the notch:** an icon and a small spinner on the left; a small avatar and a badge past 99 (`99+`) on the right. The gallery is `persistent`, so these always show.
- **The panel** (`large`, 640 × 360 pt): a page per group, with **Dark** and **Custom** at the top to switch the theme live. The custom theme (`CUSTOM_THEME`) changes the colours and the corner radii; a `ThemeProvider` puts it over the panel and the compact slots.
  - **Layout:** `Stack` with each `justify` and `align`, `Overlay` with each `align`, box style, `Spacer` and `Divider`, all in a `List`.
  - **Content:** `Text` in each style and weight, cut to one line and with tabular digits; `DateText` in each style; `Icon` sizes and colours; `Image` contained and covered; `ProgressBar` and `ProgressRing`, determinate and not.
  - **Controls:** `Button` in each variant, icon only, tinted and without a handler; `Pressable` enabled and disabled; `Toggle`, `Slider` (stepped and continuous) and `TextField`.
  - **Display:** `Badge` in each tone, at 0 (hidden), past 99 and as a label; `Chip` static and pressable; `Card` raised and outlined; `Section`; `Avatar` in both sizes, with a picture, one word and no name; `Link`.
  - **Feedback:** `Spinner` in each size, `Countdown`, `Skeleton` (shimmering), `LiveDot` (pulsing), `InlineAlert` in each tone and `Toast` (shown again with a button once it dismisses).
  - **Selection:** `SegmentedControl`, `Checkbox` (also disabled), `RadioGroup`, `Stepper` and `Tabs`.
  - **Widgets:** `Gauge` in the accent, past each threshold, held at 1 and with a display text; `Stat` rising, falling and flat; `MediaControls` with artwork and a scrubber, and with neither; a three-column `Grid` with its last row padded.

Turn on right-to-left in the simulator's controls to see the gallery mirrored, and pick another display preset to see the compact slots at its notch.

## Tests

- **`test/gallery.test.tsx`** (Vitest): the render corpus's `gallery-…` cases are the trees `Tones`, `Choices` and `CompactTrailing` render, so both renderers' snapshot tests draw what the gallery shows (spec §17); the compact slots fit every display preset's notch; the switch re-renders every page with the custom theme's tokens; the largest page stays far within the core's limits; every control on every page answers.
- **`src/index.test.tsx`** (`notcho test`): every page in both themes, in the real core, with no errors and nothing VoiceOver can't name.

After changing `Tones`, `Choices` or `CompactTrailing`, put the tree the corpus test prints in its `gallery-…` case and re-record the macOS snapshots (`SNAPSHOT_TESTING_RECORD=all bun run test`).
