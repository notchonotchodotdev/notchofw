# UI kit

`@notcho/ui` holds components built from the [built-in components](components.md), plus the theme and the `variants()` helper they use. You can use the theme and `variants()` in your own components too. The design is in [ADR 0019](adr/0019-component-model.md) and the [specification](../spec.md), §11.9.

The kit's components are below. Each reads the theme, sets the accessibility role and state it needs, and hides its decorative parts from VoiceOver. `notcho add` will copy one into your project so you can edit it. Every component also takes the [layout props](components.md#layout) `padding`, `width`, `height`, `minWidth`, `maxWidth` and `grow`, which go to its outermost node, so `<Card grow={1}>` fills the rest of its stack.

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

Import them from `@notcho/ui`. `Chip` with `onPress`, `Link` and an alert's action are controls, so they work in the expanded slot only; the rest work in every slot.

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

## The registry

The package ships `registry.json`, the list of components `notcho add` copies. Each component is an entry `{ "name", "files", "dependencies" }`: its name, its source files in the package, and the other kit components it uses:

```json
{ "name": "Section", "files": ["src/components/section.tsx"], "dependencies": ["Card"] }
```
