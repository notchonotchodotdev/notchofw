# UI kit

`@notcho/ui` holds components built from the [built-in components](components.md), plus the theme and the `variants()` helper they use. You can use the theme and `variants()` in your own components too. The design is in [ADR 0019](adr/0019-component-model.md) and the [specification](../spec.md), §11.9.

The kit ships no components yet. They come in later releases, and `notcho add` will copy one into your project so you can edit it.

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

## The registry

The package ships `registry.json`, the list of components `notcho add` copies:

```json
{ "version": 1, "components": [] }
```

Each component will be an entry `{ "name", "files", "dependencies" }`: its name, its source files in the package, and the other kit components it uses.
