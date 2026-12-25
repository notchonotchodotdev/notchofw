# UI kit

`@notcho/ui` holds components built from the [built-in components](components.md), plus the theme and the `variants()` helper they use. You can use the theme and `variants()` in your own components too: [Write a component](write-a-component.md) shows how. The design is in [ADR 0019](adr/0019-component-model.md) and the [specification](../spec.md), §11.9.

The kit's components are below. Each reads the theme, sets the accessibility role and state it needs, and hides its decorative parts from VoiceOver. [`notcho add`](#own-a-component) copies one into your project so you can edit it. Every component also takes the [layout props](components.md#layout) `padding`, `width`, `height`, `minWidth`, `maxWidth` and `grow`, which go to its outermost node, so `<Card grow={1}>` fills the rest of its stack.

## The gallery

[`examples/gallery`](https://github.com/notchonotchodotdev/notchofw/tree/main/examples/gallery) shows every built-in component and every kit component, in each variant and slot, in the dark theme and a custom one. Open it in the simulator:

```bash
cd examples/gallery
bun run dev
```

Click the notch. The panel has a tab per group (Layout, Content, Controls, Display, Feedback, Selection, Widgets), and the **Dark** and **Custom** segments at the top switch the theme live. Turn on right-to-left in the simulator's controls to see it mirrored, and pick a display preset to see the compact slots at that notch. A few of its trees are in the render corpus, so the simulator's and macOS's snapshot tests draw them too.

## Theming

A theme is a set of tokens:

| Group    | Tokens                                                                                                                  |
| -------- | ----------------------------------------------------------------------------------------------------------------------- |
| `colors` | `foreground`, `muted`, `subtle`, `accent`, `surface`, `surfaceRaised`, `border`, `success`, `warning`, `danger`, `info` |
| `text`   | `title`, `body`, `label`, `caption`, each a `Text` `style` and `weight`                                                 |
| `space`  | `xs` 2, `sm` 4, `md` 8, `lg` 12, `xl` 16                                                                                |
| `radius` | `sm` 4, `md` 8, `lg` 12, `full` 999                                                                                     |
| `size`   | `icon` (`sm` 12, `md` 16, `lg` 24) and `control` (`sm` 24, `md` 32)                                                     |

`defaultTheme` is dark, like the notch. Its colours are the [colour names](components.md), so the host draws its system colours, except `surfaceRaised` and `border`, which are hex. A colour is a colour name or a hex value: anything else fails to compile.

Read the theme with `useTheme()` and change it for a subtree with `ThemeProvider`. A provider takes only the tokens you change. The rest come from the theme above it, so providers nest:

```tsx
import { Stack, Text } from "@notcho/sdk";
import { ThemeProvider, useTheme } from "@notcho/ui";

function Title({ value }: { value: string }) {
  const t = useTheme();
  return <Text value={value} style={t.text.title.style} weight={t.text.title.weight} color={t.colors.accent} />;
}

export function Expanded() {
  return (
    <ThemeProvider theme={{ colors: { accent: "orange" } }}>
      <Stack spacing={8}>
        <Title value="Focus" />
        <ThemeProvider theme={{ colors: { accent: "green" } }}>
          <Title value="Done" />
        </ThemeProvider>
      </Stack>
    </ThemeProvider>
  );
}
```

`createTheme(overrides)` makes a whole theme from `defaultTheme` and your changes, for when you want one value to pass around. `useColorScheme()` returns `"dark"`; the notch has no light appearance yet.

## Variants

`variants()` maps a component's variant props to primitive props, like `cva` without CSS. Give it the base props, the props for each variant value and the defaults:

```tsx
import { Stack, Text } from "@notcho/sdk";
import { variants } from "@notcho/ui";

const badge = variants({
  base: { padding: 4, radius: 8 },
  variants: {
    tone: { accent: { background: "accent" }, danger: { background: "red" } },
    size: { sm: { padding: 2 }, md: {} },
  },
  defaults: { tone: "accent", size: "md" },
});

export function Badge({ label, tone }: { label: string; tone?: "accent" | "danger" }) {
  return (
    <Stack {...badge(tone ? { tone } : {})}>
      <Text value={label} />
    </Stack>
  );
}
```

Each variant's chosen value, else its default, is merged over the base in the order the variants are listed. An unknown variant or value fails to compile.

## Components

Import them from `@notcho/ui`. `Chip` with `onPress`, `Link`, an alert's action and the [selection controls](#selection-controls) are controls, so they work in the expanded slot only; the rest work in every slot.

### Badge

A count or a short status in a capsule. A count of 0 or less hides the badge, and a count above 99 shows `99+`. It is 20 pt tall, so it fits a compact slot, and its text is dark, so it reads on every tone. `tone` is `danger` (the default), `accent`, `info`, `success` or `warning`.

```tsx
import { Stack, Text } from "@notcho/sdk";
import { Badge } from "@notcho/ui";

export const Inbox = ({ unread }: { unread: number }) => (
  <Stack direction="row" spacing={6} align="center">
    <Text value="Inbox" />
    <Badge value={unread} />
    <Badge value="New" tone="accent" />
  </Stack>
);
```

### Chip

A tag or a filter in a capsule, with an optional `icon`. Without `onPress` it is a static tag. With `onPress` it is a button, 24 pt tall, that VoiceOver reads as selected when `selected` is set:

```tsx
import { Stack, useState } from "@notcho/sdk";
import { Chip } from "@notcho/ui";

export function Filters() {
  const [filter, setFilter] = useState("all");
  return (
    <Stack direction="row" spacing={6}>
      <Chip label="All" selected={filter === "all"} onPress={() => setFilter("all")} />
      <Chip label="Work" icon="star" selected={filter === "work"} onPress={() => setFilter("work")} />
      <Chip label="Beta" />
    </Stack>
  );
}
```

### Card and Section

`Card` groups its children on a raised surface (`variant="raised"`, the default), or an outlined one with `variant="outline"`. `Section` puts a `title` over a card; VoiceOver announces the title as a header:

```tsx
import { Stack, Text } from "@notcho/sdk";
import { Card, Section } from "@notcho/ui";

export const Today = () => (
  <Stack spacing={8}>
    <Section title="Today">
      <Text value="Stand-up at 10:00" />
    </Section>
    <Card variant="outline">
      <Text value="No more meetings" />
    </Card>
  </Stack>
);
```

### Avatar

A person's picture in a circle, `sm` or `md` (the default). VoiceOver reads it as one image named `name`. The initials of the first and last words of `name` are drawn under the image, so they show while it loads, and stay if it fails: a failed image tells the plugin nothing. A one-word name gives one initial; an empty one shows a person icon. Right-to-left names keep their letters in order. A remote `src` needs the `network` permission and its host, as an [`Image`](components.md#image) does.

```tsx
import { Stack } from "@notcho/sdk";
import { Avatar } from "@notcho/ui";

export const Callers = () => (
  <Stack direction="row" spacing={4}>
    <Avatar name="Ada Lovelace" src="https://example.com/ada.png" />
    <Avatar name="Grace Hopper" size="sm" />
  </Stack>
);
```

### Link

Text in the accent colour that opens `href` when pressed. `href` must be an `https://` or `mailto:` URL: any other fails to compile, and one that gets through anyway throws when the link renders. The plugin needs the `openUrl` permission; without it, a press throws `PermissionNotDeclaredError`. If the open is refused later (the user denied the permission, or the press fell outside the gesture window), `onError` gets the error; without `onError` nothing happens. Its tap target is at least 24 pt each way.

```tsx
import { Link } from "@notcho/ui";

export const Help = () => <Link href="https://notchonotcho.dev" label="Docs" onError={(error) => console.warn(error)} />;
```

### Spinner

An indeterminate ring for a busy state, `sm`, `md` (the default) or `lg`. It has no text, so `label` is required: VoiceOver reads it.

```tsx
import { Spinner } from "@notcho/ui";

export const Syncing = () => <Spinner label="Syncing" size="sm" />;
```

### Countdown

A timer counting down to `endsAt` (epoch ms), with an optional `label`. The host draws each second, so the plugin doesn't re-render; the timer stops at zero. It turns to the warning colour `warnWithin` ms before zero (a minute by default), which costs one more render.

```tsx
import { Countdown } from "@notcho/ui";

export const StandUp = ({ startsAt }: { startsAt: number }) => <Countdown endsAt={startsAt} label="Stand-up" warnWithin={5 * 60_000} />;
```

### InlineAlert and Toast

`InlineAlert` shows a `title`, an optional `message` and an optional `action` button, in the colour and icon of its `tone`: `info` (the default), `success`, `warning` or `danger`. VoiceOver announces the text as an alert. `Toast` is an `InlineAlert` that calls `onDismiss` after `duration` ms (4,000 by default); stop rendering it there. If it is unmounted first, its timer is cleared.

```tsx
import { Button, Stack, useState } from "@notcho/sdk";
import { InlineAlert, Toast } from "@notcho/ui";

export function Share({ sync }: { sync: () => void }) {
  const [copied, setCopied] = useState(false);
  return (
    <Stack spacing={8}>
      <InlineAlert tone="danger" title="Sync failed" message="Check your connection." action={{ label: "Retry", onPress: sync }} />
      <Button label="Copy link" onPress={() => setCopied(true)} />
      {copied && <Toast tone="success" title="Copied" onDismiss={() => setCopied(false)} />}
    </Stack>
  );
}
```

### Skeleton

A placeholder block while data loads, `width` wide, hidden from VoiceOver. `height` and `radius` default to the theme's small icon size and small radius. It shimmers (`animation="shimmer"`), still under Reduce Motion; notcho before the animation hint drops it with a warning and draws the block still.

```tsx
import { Text } from "@notcho/sdk";
import { Skeleton } from "@notcho/ui";

export const Title = ({ title }: { title?: string }) => (title === undefined ? <Skeleton width={120} /> : <Text value={title} />);
```

### LiveDot

A dot that pulses (`animation="pulse"`) beside something live or recording, in the small icon size and its `tone` (`danger` by default). VoiceOver reads it as an image with its `label`. It is still under Reduce Motion; notcho before the animation hint draws it still.

```tsx
import { Stack, Text } from "@notcho/sdk";
import { LiveDot } from "@notcho/ui";

export const Recording = () => (
  <Stack direction="row" spacing={4} align="center">
    <LiveDot label="Recording" />
    <Text value="REC" style="caption" />
  </Stack>
);
```

## Selection controls

`Checkbox`, `RadioGroup`, `SegmentedControl`, `Stepper` and `Tabs` are controlled: they show the `value` (or `checked`) you pass and call `onChange` with the one a press asks for, so you keep the state. Each option is a `Pressable` at least 24 pt each way. VoiceOver reads a radio, segment or tab as selected or not, with its position ("2 of 3"), and a checkbox as checked or not. A disabled option sends nothing and VoiceOver reads it as dimmed. A `value` that no option has selects none. Values are strings, so keep them in `useState("…")` or a store of strings.

From the keyboard, `Tab` moves to each option and `Space` or `Return` presses it. The arrow keys switch the panel's pages, and a plugin gets no key events, so they don't move a selection. Rows follow the system layout direction, so in a right-to-left language the segments and tabs run from the right.

### Checkbox

A box with a `label`; with `disabled` it sends nothing.

```tsx
import { useState } from "@notcho/sdk";
import { Checkbox } from "@notcho/ui";

export function Done() {
  const [done, setDone] = useState(false);
  return <Checkbox label="Done" checked={done} onChange={setDone} />;
}
```

### RadioGroup

A column of `Radio`s of which one is selected. Each `Radio` has a `value`, a `label` and an optional `disabled`. The group counts the radios among its own children for their position; a `Radio` inside another component of yours still works, but VoiceOver gets no position for it. A `Radio` outside a `RadioGroup` throws.

```tsx
import { useState } from "@notcho/sdk";
import { Radio, RadioGroup } from "@notcho/ui";

export function Size() {
  const [size, setSize] = useState("m");
  return (
    <RadioGroup value={size} onChange={setSize}>
      <Radio value="s" label="Small" />
      <Radio value="m" label="Medium" />
      <Radio value="l" label="Large" disabled />
    </RadioGroup>
  );
}
```

### SegmentedControl

A row of segments for switching modes. `options` lists each `value`, `label` and optional `disabled`; the values must be unique.

```tsx
import { useState } from "@notcho/sdk";
import { SegmentedControl } from "@notcho/ui";

const views = [
  { value: "day", label: "Day" },
  { value: "week", label: "Week" },
];

export function View() {
  const [view, setView] = useState("day");
  return <SegmentedControl options={views} value={view} onChange={setView} />;
}
```

### Stepper

A `label`, the value, and buttons that step it by `step` (1 by default), kept within `min` and `max`. The button at either end is disabled. The value is rounded to the step's decimals, so stepping 0.2 by 0.1 gives 0.3, and is shown with that many decimals. VoiceOver reads the buttons as "Decrease" and "Increase" the label, with the value.

```tsx
import { useState } from "@notcho/sdk";
import { Stepper } from "@notcho/ui";

export function Length() {
  const [minutes, setMinutes] = useState(25);
  return <Stepper label="Minutes" value={minutes} min={5} max={60} step={5} onChange={setMinutes} />;
}
```

### Tabs

A row of tabs over the selected page. `pages` lists each `value`, `label`, `content` and optional `disabled`; the values must be unique. Only the selected page is mounted: switching tabs unmounts the page you leave, so its state (a scroll position, a half-typed field) starts again when you come back. Keep state that should last above the tabs or in a store. A `value` that no page has shows the tabs alone.

```tsx
import { Text, useState } from "@notcho/sdk";
import { Tabs } from "@notcho/ui";

export function Agenda() {
  const [tab, setTab] = useState("today");
  return (
    <Tabs
      value={tab}
      onChange={setTab}
      pages={[
        { value: "today", label: "Today", content: <Text value="Stand-up at 10:00" /> },
        { value: "week", label: "Week", content: <Text value="Release on Friday" /> },
      ]}
    />
  );
}
```

## Notch widgets

Larger pieces for what a notch plugin most often shows. Each is built from the components above, like the rest of the kit.

### Gauge

A ring filled to `value` (0 to 1) with the value in the middle: a battery, a CPU, a goal. A value outside 0–1 is held within it, and `NaN` draws empty. The middle shows the value as a whole percent, in the user's locale, or your `display` text. `thresholds` colour it: each `{ at, tone }` applies from its `at` up, the highest one reached wins, and below them all it is the accent. `size` is its side, 40 by default. VoiceOver reads it as a progress bar with its `label` and the text in the middle.

```tsx
import { Gauge } from "@notcho/ui";

export const Cpu = ({ load }: { load: number }) => (
  <Gauge
    value={load}
    label="CPU"
    thresholds={[
      { at: 0.7, tone: "warning" },
      { at: 0.9, tone: "danger" },
    ]}
  />
);
```

### MediaControls

What's playing: the `artwork` (a music note stands in without one), a `title` that scrolls when it is too long for its box (on notcho before `marquee` it stays on one line, cut off), an optional `subtitle`, play or pause, the skip buttons you give a handler for, and a scrubber when the `duration` (seconds) is above 0. The scrubber shows `position`, held within the duration, and calls `onSeek` when the user lets it go. Each button is an icon with a label VoiceOver reads: Previous, Play or Pause, Next. Expanded slot only.

```tsx
import { useState } from "@notcho/sdk";
import { MediaControls } from "@notcho/ui";

export function NowPlaying() {
  const [playing, setPlaying] = useState(false);
  return (
    <MediaControls
      title="Song of the Notch"
      subtitle="The Bezels"
      artwork="assets/cover.png"
      playing={playing}
      onPlayPause={() => setPlaying(!playing)}
      onNext={() => {}}
      position={42}
      duration={215}
      onSeek={(seconds) => console.log(seconds)}
    />
  );
}
```

### Grid

Its children in rows of `columns` tiles (at least 1; a fraction is rounded down), `spacing` apart both ways (the theme's `md` by default). The tiles share each row's width, so tiles of one size line up in columns, and the last row is padded with empty cells. Children that draw nothing (`null`, `false`) take no cell.

```tsx
import { Icon } from "@notcho/sdk";
import { Grid } from "@notcho/ui";

const APPS = ["mail", "calendar", "music", "settings", "globe"] as const;

export const Shortcuts = () => (
  <Grid columns={3}>
    {APPS.map((name) => (
      <Icon key={name} name={name} size={24} />
    ))}
  </Grid>
);
```

### Stat

A `label`, a large `value` you format, and its `delta`: a rise in the success colour with an up arrow, a fall in the danger colour with a down arrow, no change muted. The change shows its size, formatted by notcho in the user's locale as a percent (`0.12` is 12 %, the default) or with `deltaStyle="decimal"` a plain number; the arrow is its sign, so it reads the same in a right-to-left language. VoiceOver reads the direction as Up or Down.

```tsx
import { Stack } from "@notcho/sdk";
import { Stat } from "@notcho/ui";

export const Dashboard = () => (
  <Stack direction="row" spacing={16}>
    <Stat label="Visitors" value="1,204" delta={0.12} />
    <Stat label="Errors" value="3" delta={-2} deltaStyle="decimal" />
  </Stack>
);
```

## Own a component

`notcho add` copies a component's source from the `@notcho/ui` installed in your project into `src/components/ui/`, so you can change anything about it. It never goes online.

```bash
notcho add section toast    # section.tsx, toast.tsx and the card.tsx and inline-alert.tsx they use
notcho add section --dry-run   # print the files it would write
notcho add card --diff      # show how your copy differs from the installed @notcho/ui
```

- Names are the components' names in any case, dashes optional: `inline-alert` or `InlineAlert`. An unknown name gets the closest one suggested and the list.
- A component it uses is copied too, once however many need it, and imported from its copy. Every other import of the package's own files (the theme, `useTheme`, `variants`, the layout props) is rewritten to `@notcho/ui`, so the copy compiles as it is. Import your copy instead of the package's: `import { Section } from "./components/ui/section.tsx"`.
- Each copy starts with a comment naming the `@notcho/ui` version it came from. Upgrading `@notcho/ui` never changes your copies; `--diff` shows what changed upstream, as a unified diff from your copy to the installed version.
- A file that is already there stops it, naming the file, and nothing is written; `--overwrite` replaces the files of the components you name. A component they use that you already have is kept, since it may hold your edits; name it to replace it.
- The copies are written as a new project's Biome formats them (120 columns, imports organized), so `bun run lint` passes on them as they are.
- Without `@notcho/ui` installed it says to run `bun add @notcho/ui`.

## The registry

The package ships `registry.json`, the list of components `notcho add` copies. Each component is an entry `{ "name", "files", "dependencies" }`: its name, its source files in the package, and the other kit components it uses:

```json
{ "name": "Section", "files": ["src/components/section.tsx"], "dependencies": ["Card"] }
```
