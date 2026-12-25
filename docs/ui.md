# UI kit

`@notcho/ui` holds components built from the [built-in components](components.md), plus the theme and the `variants()` helper they use. You can use the theme and `variants()` in your own components too. The design is in [ADR 0019](adr/0019-component-model.md) and the [specification](../spec.md), §11.9.

The kit's components are below. Each reads the theme, sets the accessibility role and state it needs, and hides its decorative parts from VoiceOver. [`notcho add`](#own-a-component) copies one into your project so you can edit it. Every component also takes the [layout props](components.md#layout) `padding`, `width`, `height`, `minWidth`, `maxWidth` and `grow`, which go to its outermost node, so `<Card grow={1}>` fills the rest of its stack.

## The gallery

[`examples/gallery`](../examples/gallery) shows every built-in component and every kit component, in each variant and slot, in the dark theme and a custom one. Open it in the simulator:

```bash
cd examples/gallery
bun run dev
```

Click the notch. The panel has a page per group (Layout, Content, Controls, Display, Feedback, Selection), and **Dark** and **Custom** at the top switch the theme live. Turn on right-to-left in the simulator's controls to see it mirrored, and pick a display preset to see the compact slots at that notch. A few of its trees are in the render corpus, so the simulator's and macOS's snapshot tests draw them too.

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
<Badge value={unread} />
<Badge value="New" tone="accent" />
```

### Chip

A tag or a filter in a capsule, with an optional `icon`. Without `onPress` it is a static tag. With `onPress` it is a button, 24 pt tall, that VoiceOver reads as selected when `selected` is set:

```tsx
<Chip label="Work" icon="star" selected={filter === "work"} onPress={() => setFilter("work")} />;
```

### Card and Section

`Card` groups its children on a raised surface, or an outlined one with `variant="outline"`. `Section` puts a title over a card; VoiceOver announces the title as a header:

```tsx
<Section title="Today">
  <Text value="Stand-up at 10:00" />
</Section>;
```

### Avatar

A person's picture in a circle, `sm` or `md` (the default). VoiceOver reads it as one image named `name`. The initials of the first and last words of `name` are drawn under the image, so they show while it loads, and stay if it fails: a failed image tells the plugin nothing. A one-word name gives one initial; an empty one shows a person icon. Right-to-left names keep their letters in order.

```tsx
<Avatar name="Ada Lovelace" src="https://example.com/ada.png" />;
```

### Link

Text in the accent colour that opens `href` when pressed. `href` must be an `https://` or `mailto:` URL: any other fails to compile, and one that gets through anyway throws when the link renders. The plugin needs the `openUrl` permission; without it, a press throws `PermissionNotDeclaredError`. If the open is refused later (the user denied the permission, or the press fell outside the gesture window), `onError` gets the error; without `onError` nothing happens. Its tap target is at least 24 pt each way.

```tsx
<Link href="https://notchonotcho.dev" label="Docs" />;
```

### Spinner

An indeterminate ring for a busy state, `sm`, `md` (the default) or `lg`. It has no text, so `label` is required: VoiceOver reads it.

```tsx
<Spinner label="Syncing" size="sm" />;
```

### Countdown

A timer counting down to `endsAt` (epoch ms), with an optional `label`. The host draws each second, so the plugin doesn't re-render; the timer stops at zero. It turns to the warning colour `warnWithin` ms before zero (a minute by default), which costs one more render.

```tsx
<Countdown endsAt={meeting.start} label="Stand-up" warnWithin={5 * 60_000} />;
```

### InlineAlert and Toast

`InlineAlert` shows a `title`, an optional `message` and an optional `action` button, in the colour and icon of its `tone`: `info` (the default), `success`, `warning` or `danger`. VoiceOver announces the text as an alert. `Toast` is an `InlineAlert` that calls `onDismiss` after `duration` ms (4,000 by default); stop rendering it there. If it is unmounted first, its timer is cleared.

```tsx
{
  copied && <Toast tone="success" title="Copied" onDismiss={() => setCopied(false)} />;
}
<InlineAlert tone="danger" title="Sync failed" action={{ label: "Retry", onPress: sync }} />;
```

### Skeleton

A static placeholder block while data loads, `width` wide, hidden from VoiceOver. `height` and `radius` default to the theme's small icon size and small radius.

```tsx
{
  loading ? <Skeleton width={120} /> : <Text value={title} />;
}
```

## Selection controls

`Checkbox`, `RadioGroup`, `SegmentedControl`, `Stepper` and `Tabs` are controlled: they show the `value` (or `checked`) you pass and call `onChange` with the one a press asks for, so you keep the state. Each option is a `Pressable` at least 24 pt each way. VoiceOver reads a radio, segment or tab as selected or not, with its position ("2 of 3"), and a checkbox as checked or not. A disabled option sends nothing and VoiceOver reads it as dimmed. A `value` that no option has selects none.

From the keyboard, `Tab` moves to each option and `Space` or `Return` presses it. The arrow keys switch the panel's pages, and a plugin gets no key events, so they don't move a selection. Rows follow the system layout direction, so in a right-to-left language the segments and tabs run from the right.

### Checkbox

A box with a `label`; with `disabled` it sends nothing.

```tsx
<Checkbox label="Done" checked={task.done} onChange={(done) => update(task.id, { done })} />;
```

### RadioGroup

A column of `Radio`s of which one is selected. Each `Radio` has a `value`, a `label` and an optional `disabled`. The group counts the radios among its own children for their position; a `Radio` inside another component of yours still works, but VoiceOver gets no position for it. A `Radio` outside a `RadioGroup` throws.

```tsx
<RadioGroup value={size} onChange={setSize}>
  <Radio value="s" label="Small" />
  <Radio value="m" label="Medium" />
  <Radio value="l" label="Large" disabled />
</RadioGroup>;
```

### SegmentedControl

A row of segments for switching modes. `options` lists each `value`, `label` and optional `disabled`; the values must be unique.

```tsx
<SegmentedControl
  options={[
    { value: "day", label: "Day" },
    { value: "week", label: "Week" },
  ]}
  value={view}
  onChange={setView}
/>;
```

### Stepper

A `label`, the value, and buttons that step it by `step` (1 by default), kept within `min` and `max`. The button at either end is disabled. The value is rounded to the step's decimals, so stepping 0.2 by 0.1 gives 0.3, and is shown with that many decimals. VoiceOver reads the buttons as "Decrease" and "Increase" the label, with the value.

```tsx
<Stepper label="Minutes" value={minutes} min={5} max={60} step={5} onChange={setMinutes} />;
```

### Tabs

A row of tabs over the selected page. `pages` lists each `value`, `label`, `content` and optional `disabled`; the values must be unique. Only the selected page is mounted: switching tabs unmounts the page you leave, so its state (a scroll position, a half-typed field) starts again when you come back. Keep state that should last above the tabs or in a store. A `value` that no page has shows the tabs alone.

```tsx
<Tabs
  value={tab}
  onChange={setTab}
  pages={[
    { value: "today", label: "Today", content: <Today /> },
    { value: "week", label: "Week", content: <Week /> },
  ]}
/>;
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
- The copies keep the package's formatting: run your formatter on them (`bunx biome check --write src`).
- Without `@notcho/ui` installed it says to run `bun add @notcho/ui`.

## The registry

The package ships `registry.json`, the list of components `notcho add` copies. Each component is an entry `{ "name", "files", "dependencies" }`: its name, its source files in the package, and the other kit components it uses:

```json
{ "name": "Section", "files": ["src/components/section.tsx"], "dependencies": ["Card"] }
```
