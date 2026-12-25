# Components

A plugin draws with 19 built-in components. Import them from `@notcho/sdk` and use them in JSX. The host draws each one with native controls. The design is in the [specification](../spec.md), §10.4–§10.6. To theme components built from these, see the [UI kit](ui.md).

Every prop is optional unless it says **required**. Defaults are listed. Units are points.

## Which slot takes what

The notch has three slots: `compact.leading` and `compact.trailing` beside the notch, and `expanded`, the panel it opens into. Interactive components and a few others are for `expanded` only:

| Component                                                                                                     | Slots    |
| ------------------------------------------------------------------------------------------------------------- | -------- |
| `Stack`, `Overlay`, `Spacer`, `Text`, `DateText`, `Icon`, `Image`, `ProgressBar`, `ProgressRing`, `Sparkline` | all      |
| `Divider`, `Button`, `Toggle`, `Slider`, `TextField`, `List`, `Pressable`, `Menu`, `MenuItem`                 | expanded |

A component in the wrong slot rejects the frame. The compact slots are at most the notch's height; anything taller is clipped.

## Props every component takes

| Prop                   | Value                                                                                |
| ---------------------- | ------------------------------------------------------------------------------------ |
| `padding`              | ≥ 0                                                                                  |
| `width`, `height`      | ≥ 0 (above 0 on `Image`)                                                             |
| `minWidth`, `maxWidth` | ≥ 0, with `minWidth` at most `maxWidth`                                              |
| `grow`                 | ≥ 0. The component's share of its `Stack`'s free space. No effect outside a `Stack`. |
| `opacity`              | 0–1, default `1`. Fades the component and everything inside it.                      |
| `accessibilityHidden`  | `true` hides it from VoiceOver.                                                      |
| `accessibilityRole`    | What VoiceOver says it is (below).                                                   |
| `accessibilityState`   | `{ selected?, checked?, disabled? }`, each `true` or `false`.                        |
| `accessibilityValue`   | Text read as its value, such as `"3 of 5"`. At most 4 KB.                            |

Interactive components (`Button`, `Toggle`, `Slider`, `TextField`, `Pressable`, `Menu`) also take `accessibilityLabel`.

`accessibilityRole` is one of `button`, `checkbox`, `radio`, `tab`, `link`, `header`, `image`, `progressbar`, `adjustable` or `alert`; any other value rejects the frame. Use the role, state and value to make a control you built from a `Pressable` read like the real thing:

```tsx
import { Icon, Pressable, Stack, Text, useState } from "@notcho/sdk";

export function Task() {
  const [done, setDone] = useState(false);
  return (
    <Pressable
      onPress={() => setDone(!done)}
      accessibilityLabel="Water the plants"
      accessibilityRole="checkbox"
      accessibilityState={{ checked: done }}
    >
      <Stack direction="row" spacing={6} align="center">
        <Icon name={done ? "circle-filled" : "circle"} accessibilityHidden />
        <Text>Water the plants</Text>
      </Stack>
    </Pressable>
  );
}
```

- `checked` is read only with the `checkbox` or `radio` role; on any other it is ignored.
- `disabled` makes VoiceOver read the component as dimmed. It changes nothing else: a `Button`, `Toggle`, `Slider`, `TextField` or `Pressable` reads its own state instead (no handler, or a disabled `Pressable`).
- `accessibilityHidden` wins: a hidden component's role, state and value aren't read.
- A component that isn't a control and has a role, state or value is read as one element, with everything inside it.

`notcho validate` fails a `Button` with only an icon and no `accessibilityLabel`, a `Pressable` without an `accessibilityLabel`, and an `Image` without an `accessibilityValue` saying what it shows; each may be `accessibilityHidden` instead, when it is decoration. It warns when a hex `Text` or `Icon` `color` on the hex `background` of the `Stack` or `Overlay` around it is under WCAG AA contrast: 4.5:1 for text, 3:1 for icons. Colour names, translucent colours and backgrounds it can't see aren't checked.

Only `Stack`, `Overlay`, `List` and `Pressable` take children. There is no absolute positioning.

## Colours

A `color` is a name or a hex value. Names: `primary`, `secondary`, `tertiary`, `accent`, `red`, `orange`, `yellow`, `green`, `mint`, `teal`, `cyan`, `blue`, `indigo`, `purple`, `pink`, `brown`, `gray`, `white`, `black`. Hex: `#RGB`, `#RRGGBB` or `#RRGGBBAA`. The notch is always black and always dark.

## Layout

### `Stack`

Lays its children out in a row or a column.

![A column of a headline and body text](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-column-defaults.png)

| Prop        | Values                                                   | Default  |
| ----------- | -------------------------------------------------------- | -------- |
| `direction` | `"row"`, `"column"`                                      | `column` |
| `spacing`   | ≥ 0                                                      | `0`      |
| `align`     | `"start"`, `"center"`, `"end"`, `"stretch"` (cross axis) | `start`  |
| `justify`   | `"start"`, `"center"`, `"end"`, `"between"` (main axis)  | `start`  |
| `animation` | `"none"`, `"shimmer"`, `"pulse"` ([below](#animation))   | `none`   |

A `row` follows the system's layout direction, so it is mirrored in right-to-left languages.

```tsx
import { Icon, Stack, Text } from "@notcho/sdk";

export const Row = () => (
  <Stack direction="row" spacing={8} align="center">
    <Icon name="music" />
    <Text>Now playing</Text>
  </Stack>
);
```

### `Overlay`

Stacks its children on top of each other, the first at the back.

![Text centred in a sized, rounded Overlay](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-overlay-sized.png)

| Prop    | Values                                                                                                        | Default  |
| ------- | ------------------------------------------------------------------------------------------------------------- | -------- |
| `align` | `"topStart"`, `"top"`, `"topEnd"`, `"start"`, `"center"`, `"end"`, `"bottomStart"`, `"bottom"`, `"bottomEnd"` | `center` |

Start and end follow the layout direction.

```tsx
import { Overlay, ProgressRing, Text } from "@notcho/sdk";

export const Ring = () => (
  <Overlay>
    <ProgressRing value={0.6} size={40} />
    <Text style="caption">60%</Text>
  </Overlay>
);
```

### Box style

`Stack` and `Overlay` also draw a box, so a card, a badge or a chip needs no component of its own. The box is the component's padding box, and its style moves no layout.

| Prop          | Values                    | Default                      |
| ------------- | ------------------------- | ---------------------------- |
| `background`  | a [colour](#colours)      | none                         |
| `radius`      | ≥ 0, the corners' radius  | `0`                          |
| `borderColor` | a [colour](#colours)      | `tertiary` given a width     |
| `borderWidth` | ≥ 0, drawn inside the box | `1` given a colour, else `0` |

A radius above half the shorter side draws a capsule. A rounded box clips its children to its corners. An older host that doesn't know these props drops them with a warning and draws the plain layout.

```tsx
import { Overlay, Stack, Text } from "@notcho/sdk";

export const Card = () => (
  <Stack spacing={6} padding={10} background="#2C2C2E" radius={12} borderColor="orange" borderWidth={2}>
    <Stack direction="row" spacing={6} align="center">
      <Text style="headline">Focus</Text>
      <Overlay padding={3} background="red" radius={100}>
        <Text style="caption">3</Text>
      </Overlay>
    </Stack>
    <Text opacity={0.5}>Half opacity</Text>
  </Stack>
);
```

### `Spacer`

Fills the free space in a `Stack`. `minLength` (≥ 0) is the least space it takes.

![A Spacer pushing two labels to the row's ends](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-row-spacer-min.png)

### `Divider`

A thin line between sections. Expanded only. No props of its own.

![A Divider between the rows of a List](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-list-with-dividers.png)

### `List`

A scrolling list of its children. Expanded only. No props of its own.

![A List of two rows with a divider](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-list-with-dividers.png)

```tsx
import { Divider, List, Text } from "@notcho/sdk";

const tasks = ["Write docs", "Ship 1.0"];

export const Tasks = () => (
  <List>
    {tasks.map((task) => (
      <Text key={task}>{task}</Text>
    ))}
    <Divider />
    <Text color="secondary">{`${tasks.length} tasks`}</Text>
  </List>
);
```

Give each child of a list a `key`, so it keeps its state when the list changes.

## Content

### `Text`

Shows text. Give it exactly one of: string children, a `value`, or a `format`.

![Text in styles, colours and tabular digits](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-text-styled-digits.png)

| Prop            | Values                                                                                                     | Default   |
| --------------- | ---------------------------------------------------------------------------------------------------------- | --------- |
| `value`         | a string                                                                                                   |           |
| `format`        | from `format.number`, `format.date` or `format.relative` ([SDK](sdk.md#format))                            |           |
| `style`         | `"largeTitle"`, `"title"`, `"headline"`, `"body"`, `"callout"`, `"subheadline"`, `"footnote"`, `"caption"` | `body`    |
| `weight`        | `"regular"`, `"medium"`, `"semibold"`, `"bold"`                                                            | `regular` |
| `color`         | a colour                                                                                                   |           |
| `lines`         | a whole number ≥ 1                                                                                         | no limit  |
| `tabularDigits` | `true` draws every digit the same width, so a changing number doesn't shift                                | `false`   |
| `marquee`       | `true`, or `{ speed, delay }`: scrolls text too long for its box                                           | `false`   |

Numbers aren't text: `<Text>{count}</Text>` is an error. Write `{String(count)}`, or use a `format` to show it in the user's locale.

```tsx
import { format, Text } from "@notcho/sdk";

export const Battery = ({ level }: { level: number }) => (
  <Text style="headline" color={level < 0.2 ? "red" : "green"} format={format.number(level, { style: "percent" })} />
);
```

#### Scrolling text

`marquee` scrolls a text too long for its box, a song title in a compact slot say, on one line. notcho times it, with no renders from your plugin.

![A song title scrolling beside a music icon in a compact slot](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-marquee-compact.png)

- `speed` is points a second, above 0 (`30`); `delay` is the seconds it waits before it starts, 0 or more (`1.5`). `true` takes both defaults.
- Text that fits doesn't move. Text that doesn't waits its `delay`, then moves toward its start with a copy 24 points behind, and loops where the copy takes its place.
- It draws on one line, whatever its `lines`. In a right-to-left language it starts at the right and moves right.
- Under Reduce Motion it doesn't move: it is cut short with an ellipsis. It runs only while it is showing, and starts again from its delay when the panel opens.
- A new render with the same text doesn't restart it.
- notcho before `marquee` drops the prop with a warning and wraps the text. Set `lines={1}` too, so it is cut to one line there; or check `ctx.supports("prop.Text.marquee")`.

![A short text that fits and a long one cut at its box, right to left](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-marquee-right-to-left.png)

```tsx
import { Icon, Stack, Text } from "@notcho/sdk";

export const NowPlaying = ({ title }: { title: string }) => (
  <Stack direction="row" spacing={4} align="center">
    <Icon name="music" size={12} />
    <Text value={title} style="caption" lines={1} marquee />
  </Stack>
);
```

### `DateText`

A date or time the host keeps up to date, with no re-render from the plugin.

![A countdown timer and a time as DateText](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-text-styled-digits.png)

| Prop            | Values                                                     | Default   |
| --------------- | ---------------------------------------------------------- | --------- |
| `style`         | **required**: `"clock"`, `"time"`, `"timer"`, `"relative"` |           |
| `date`          | epoch ms; not needed for `clock`                           |           |
| `countsDown`    | `true` stops a `timer` at zero                             | `false`   |
| `textStyle`     | `Text`'s `style` values                                    | `body`    |
| `weight`        | `Text`'s `weight` values                                   | `regular` |
| `color`         | a colour                                                   |           |
| `tabularDigits` | `false` lets digits take their own widths                  | `true`    |

- `clock` shows the current time.
- `time` shows `date`'s time of day.
- `timer` counts to or from `date`.
- `relative` shows "in 5 min" or "3 min ago".

It is styled as `Text` is, with `textStyle` in place of `style` (which says what the date shows). Its digits are tabular unless `tabularDigits` is `false`, so a ticking time doesn't jitter.

```tsx
import { DateText } from "@notcho/sdk";

export const Countdown = ({ endsAt }: { endsAt: number }) => (
  <DateText date={endsAt} style="timer" countsDown textStyle="largeTitle" weight="semibold" color="orange" />
);
```

### `Icon`

| Prop        | Values                                                 | Default |
| ----------- | ------------------------------------------------------ | ------- |
| `name`      | **required**: an icon name                             |         |
| `size`      | > 0                                                    | `16`    |
| `color`     | a colour                                               |         |
| `animation` | `"none"`, `"shimmer"`, `"pulse"` ([below](#animation)) | `none`  |

![Filled and empty circle icons in a compact slot](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-icon-circles.png)

About 100 kebab-case names, such as `play`, `pause`, `timer`, `bell`, `sun`, `cloud-rain`, `battery-charging` and `check`, and `circle` and `circle-filled` for dots and status (an 8 pt `circle-filled` is a dot). The `IconName` type lists them all, so an unknown name fails to compile. Each is an SF Symbol on macOS and a [Lucide](https://lucide.dev) icon in the simulator; the mapping is in [`icons.json`](https://github.com/notchonotchodotdev/notchofw/blob/main/crates/notcho-protocol/generated/icons.json).

#### Animation

`animation` on a `Stack` or an `Icon` asks notcho to animate it, with no renders from your plugin: `shimmer` sweeps a dimmer band across it, left to right, as over a placeholder that is loading; `pulse` fades it to 40 % and back, as a live or recording dot. Each loops every 1.5 seconds.

![A pulsing live dot and two shimmering placeholder bars, drawn at their start](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-animation-hints.png)

- Under Reduce Motion it doesn't move.
- It runs only while its slot is showing, and starts again when it shows.
- An `animation` notcho doesn't know rejects the frame, so check `ctx.supports("prop.Stack.animation")` or `ctx.supports("prop.Icon.animation")` before you send one a later SDK adds. notcho before `animation` drops it with a warning and draws the node still.
- `Skeleton` and `LiveDot` in the [UI kit](ui.md) use it.

```tsx
import { Icon, Stack, Text } from "@notcho/sdk";

export const Live = () => (
  <Stack direction="row" spacing={4} align="center">
    <Icon name="circle-filled" size={12} color="red" animation="pulse" />
    <Text value="Live" style="caption" />
  </Stack>
);
```

### `Image`

| Prop              | Values                                          | Default        |
| ----------------- | ----------------------------------------------- | -------------- |
| `src`             | **required**: a package path or an `https:` URL |                |
| `width`, `height` | > 0                                             | intrinsic size |
| `fit`             | `"contain"`, `"cover"`                          | `contain`      |
| `radius`          | ≥ 0                                             | `0`            |

![An Image's placeholder with an icon over its corner](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-overlay-bottom-end.png)

- A package path points into your project's `assets/` folder, such as `assets/logo.png`. No `..` and no absolute paths. It needs no permission.
- An `https:` URL needs the `network` permission and its host in `network.hosts`. The host fetches it, not the renderer.
- PNG, JPEG, GIF (first frame) and WebP. No SVG. At most 4096 × 4096 px.
- While an image loads, or if it fails, a placeholder shows.
- Say what it shows with `accessibilityValue` (and the `image` role), or hide decoration with `accessibilityHidden`; `notcho validate` fails an `Image` with neither.

```tsx
import { Image } from "@notcho/sdk";

export const Cover = () => (
  <Image src="assets/cover.png" width={48} height={48} fit="cover" radius={8} accessibilityRole="image" accessibilityValue="Album cover" />
);
```

### `ProgressBar`

| Prop    | Values                              | Default       |
| ------- | ----------------------------------- | ------------- |
| `value` | 0–1; leave it out for indeterminate | indeterminate |
| `color` | a colour                            |               |

![A half-full ProgressBar and an indeterminate one](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-column-stretch.png)

### `ProgressRing`

| Prop        | Values                              | Default       |
| ----------- | ----------------------------------- | ------------- |
| `value`     | 0–1; leave it out for indeterminate | indeterminate |
| `size`      | > 0                                 | `20`          |
| `lineWidth` | > 0                                 | `3`           |
| `color`     | a colour                            |               |

![A ProgressRing at 40 % in a compact slot](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-row-end.png)

```tsx
import { ProgressBar, ProgressRing, Stack } from "@notcho/sdk";

export const Download = ({ done }: { done: number }) => (
  <Stack direction="row" spacing={8} align="center">
    <ProgressRing value={done} color="blue" />
    <ProgressBar value={done} grow={1} />
  </Stack>
);
```

### `Sparkline`

A small chart of up to 256 numbers, oldest first: CPU, network, a price or a heart rate at a glance, in any slot.

![Line, filled and bar sparklines, then one value, equal values, no values and values held to a range](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-sparkline-kinds.png)

| Prop        | Values                                                  | Default           |
| ----------- | ------------------------------------------------------- | ----------------- |
| `values`    | **required**: at most 256 numbers                       |                   |
| `kind`      | `line`, `bar`                                           | `line`            |
| `color`     | a colour                                                | the accent colour |
| `lineWidth` | > 0, a line's width                                     | `1.5`             |
| `fill`      | `true` fills the area under a line at a quarter opacity | `false`           |
| `min`       | the value at the bottom, below `max`                    | the lowest value  |
| `max`       | the value at the top                                    | the highest value |

- It is 64 × 20 unless you give it a `width` or a `height`; the chart stretches to its box and the line keeps its width.
- Values outside `min`…`max` are held at the edge. With no range (one value, or all equal) they sit at the middle; one value draws a flat line across.
- No values draws nothing in its box. A value that isn't a number (JavaScript sends `NaN` and `Infinity` as `null`), more than 256 values, or a `min` not below `max` rejects the frame.
- Time runs left to right in every language: it isn't mirrored in a right-to-left one.
- VoiceOver reads it as an image whose value is “Lowest 1, highest 9, last 4”; an `accessibilityValue` of yours replaces that.
- notcho before `Sparkline` drops it with a warning. Check `ctx.supports("component.Sparkline")` in `onLoad`, and draw a `Text` of the last value there instead.

![A CPU sparkline beside its icon in a right-to-left compact slot](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-sparkline-compact-right-to-left.png)

```tsx
import { definePlugin, Icon, Sparkline, Stack, Text } from "@notcho/sdk";

let charts = true;
const cpu = [20, 35, 30, 60, 45, 80];

export default definePlugin({
  onLoad(ctx) {
    charts = ctx.supports("component.Sparkline");
  },
  compact: {
    leading: () => (
      <Stack direction="row" spacing={4} align="center">
        <Icon name="cpu" size={12} />
        {charts ? <Sparkline values={cpu} width={40} height={16} color="green" /> : <Text style="caption">{`${cpu.at(-1)}%`}</Text>}
      </Stack>
    ),
  },
});
```

## Controls

Controls are expanded only. Their handlers run with a 1 s user-gesture window, so a press can read the clipboard or open a link. Inputs are controlled: pass the current `value` and update it in `onChange`. While the user is dragging or typing, the host keeps its own value, so a slow render doesn't fight the user.

### `Button`

| Prop                 | Values                                                 | Default     |
| -------------------- | ------------------------------------------------------ | ----------- |
| `label`              | a string                                               |             |
| `icon`               | an icon name                                           |             |
| `variant`            | `"primary"`, `"secondary"`, `"plain"`, `"destructive"` | `secondary` |
| `color`              | a colour: a primary button's fill, another's label     | variant's   |
| `onPress`            | `() => void`                                           |             |
| `accessibilityLabel` | **required** when the button has an icon and no label  |             |

![Media buttons spread along a row](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-row-between.png)

A button needs a `label`, an `icon`, or both. The types enforce both rules.

A `color` tints the button with your plugin's colour; without one a primary button takes the system accent. Contrast is yours to keep: notcho checks only that it is a colour, so pick a fill the label stays readable on (the label is white on macOS) and a label colour that reads on black.

```tsx
import { Button, Stack } from "@notcho/sdk";

export const Player = ({ playing, toggle }: { playing: boolean; toggle: () => void }) => (
  <Stack direction="row" spacing={8}>
    <Button icon={playing ? "pause" : "play"} accessibilityLabel={playing ? "Pause" : "Play"} onPress={toggle} />
    <Button label="Skip" variant="plain" onPress={() => {}} />
  </Stack>
);
```

### `Pressable`

A container you can press, for a control `Button` can't draw: a chip, a segment, a list row. Its children are its whole look, laid out as in a `Stack` with the defaults (a column, at the start); notcho adds only a highlight while it is hovered or pressed.

![Chips built from Pressable](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-pressable-chips.png)

| Prop                 | Values                             | Default |
| -------------------- | ---------------------------------- | ------- |
| `disabled`           | `true`, `false`                    | `false` |
| `onPress`            | `() => void`                       |         |
| `accessibilityLabel` | what VoiceOver reads for the whole |         |

- A click anywhere in it presses it. The innermost control wins: in a `Pressable` inside a `Pressable` only the inner one fires, and a `Button`, `Toggle`, `Slider` or `TextField` inside keeps its own input.
- It is in the Tab order, and Space or Return presses it while it has focus.
- Disabled, or without `onPress`, it sends nothing, gets no highlight, leaves the Tab order and VoiceOver reads it as dimmed, but it looks the same: dim it yourself with `opacity`.
- It takes no box style. Put a `Stack` inside for a background, a radius or a border.
- notcho before `Pressable` drops it, and everything in it, with a warning. Check `ctx.supports("component.Pressable")` in `onLoad` and draw a `Button` there instead.

```tsx
import { definePlugin, Button, Pressable, Stack, Text } from "@notcho/sdk";

let pressable = true;

const Chip = ({ label, onPress }: { label: string; onPress: () => void }) =>
  pressable ? (
    <Pressable accessibilityLabel={label} onPress={onPress}>
      <Stack padding={6} background="#2C2C2E" radius={100}>
        <Text style="subheadline">{label}</Text>
      </Stack>
    </Pressable>
  ) : (
    <Button label={label} onPress={onPress} />
  );

export default definePlugin({
  onLoad(ctx) {
    pressable = ctx.supports("component.Pressable");
  },
  expanded: () => <Chip label="Focus" onPress={() => {}} />,
});
```

### `Toggle`

| Prop       | Values                        |
| ---------- | ----------------------------- |
| `value`    | **required**: `true`, `false` |
| `label`    | **required**: a string        |
| `onChange` | `(value: boolean) => void`    |

![A Toggle switch and a Slider under a header](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-nested-keyed.png)

The switch flips at once, then follows your next render.

### `Slider`

| Prop       | Values                                                              |
| ---------- | ------------------------------------------------------------------- |
| `value`    | **required**: within `min`…`max`                                    |
| `min`      | **required**: below `max`                                           |
| `max`      | **required**                                                        |
| `step`     | > 0; continuous when left out                                       |
| `color`    | a colour for the track; the system accent when left out             |
| `onChange` | `(value: number) => void`, at most 30 times a second while dragging |
| `onCommit` | `(value: number) => void`, once at the end of a drag                |

![A Slider filling the row beside its label](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-row-slider-fills.png)

```tsx
import { Slider, Stack, Toggle, useState } from "@notcho/sdk";

export function Volume() {
  const [volume, setVolume] = useState(0.5);
  const [muted, setMuted] = useState(false);
  return (
    <Stack spacing={8}>
      <Slider value={volume} min={0} max={1} step={0.05} accessibilityLabel="Volume" onChange={setVolume} />
      <Toggle value={muted} label="Mute" onChange={setMuted} />
    </Stack>
  );
}
```

### `TextField`

| Prop          | Values                               |
| ------------- | ------------------------------------ |
| `value`       | **required**: a string               |
| `placeholder` | a string                             |
| `onChange`    | `(value: string) => void`            |
| `onSubmit`    | `(value: string) => void`, on Return |

![An empty TextField with its placeholder](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-column-controls-fill.png)

`onChange` doesn't fire while an input method is composing (Japanese, Chinese, …), only once the text is entered.

```tsx
import { TextField, useState } from "@notcho/sdk";

export function Note() {
  const [text, setText] = useState("");
  return <TextField value={text} placeholder="Quick note" accessibilityLabel="Note" onChange={setText} onSubmit={() => setText("")} />;
}
```

### `Menu`

A button that opens a menu of actions, for what doesn't need room in the panel: sort, share, delete. On the Mac it is a native menu, which stays on screen over the notch's edge and takes the arrow keys, Return, Escape and VoiceOver; the simulator draws it as a popup that does the same.

![A Sort menu, an icon-only menu and an empty one, closed](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-menu-triggers.png)

| Prop                 | Values                                              |
| -------------------- | --------------------------------------------------- |
| `label`              | a string                                            |
| `icon`               | an icon name                                        |
| `accessibilityLabel` | **required** when the menu has an icon and no label |
| children             | `MenuItem`s only                                    |

- It needs a `label`, an `icon`, or both, and is drawn like a secondary `Button`.
- It holds only `MenuItem`s: anything else in it, a `Menu` inside it included, rejects the frame. There are no submenus.
- With no item that can be chosen (none, or all disabled or without `onSelect`) it is dimmed, doesn't open and leaves the Tab order. If the last one goes while it is open, it closes.
- notcho before `Menu` drops it, and its items, with a warning. Check `ctx.supports("component.Menu")` in `onLoad`, and draw `Button`s there instead.

### `MenuItem`

One action in a `Menu`, shown only while the menu is open.

![The items are in the menus above, drawn when one opens](../hosts/macos/NotchoHostKit/Tests/NotchoHostKitTests/__Snapshots__/RenderSnapshotTests/corpusTreeDrawsAsRecorded-name.macos-27-2-menu-triggers.png)

| Prop          | Values                                       | Default |
| ------------- | -------------------------------------------- | ------- |
| `label`       | **required**: a string, what VoiceOver reads |         |
| `icon`        | an icon name                                 |         |
| `destructive` | `true` draws it in red                       | `false` |
| `disabled`    | `true` dims it, and it can't be chosen       | `false` |
| `onSelect`    | `() => void`                                 |         |

- It goes only in a `Menu`; anywhere else it rejects the frame.
- Choosing it closes the menu and runs `onSelect` with the user-gesture window. An item you remove while the menu is open stays chosen as it was drawn: its handler still runs if your plugin rendered it at most two renders ago, and is ignored after that.

```tsx
import { Button, definePlugin, Menu, MenuItem, Stack } from "@notcho/sdk";

let menus = true;

const Actions = ({ share, remove }: { share: () => void; remove: () => void }) =>
  menus ? (
    <Menu icon="more-horizontal" accessibilityLabel="More">
      <MenuItem label="Share" icon="share" onSelect={share} />
      <MenuItem label="Delete" icon="trash" destructive onSelect={remove} />
    </Menu>
  ) : (
    <Stack direction="row" spacing={4}>
      <Button icon="share" accessibilityLabel="Share" onPress={share} />
      <Button icon="trash" accessibilityLabel="Delete" variant="destructive" onPress={remove} />
    </Stack>
  );

export default definePlugin({
  onLoad(ctx) {
    menus = ctx.supports("component.Menu");
  },
  expanded: () => <Actions share={() => {}} remove={() => {}} />,
});
```

## When a tree is refused

The core checks every frame before drawing it. An invalid value (wrong type, out of range, `NaN`), a component in the wrong slot, children on a component that takes none, or a frame over the [limits](sdk.md#limits) rejects the frame: the plugin's log gets the error with the node's path (`expanded > Stack[0] > Button[2].label`), and the last good frame stays. An unknown component or prop, from a newer SDK, is dropped with a warning.
