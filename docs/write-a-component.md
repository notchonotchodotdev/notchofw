# Write a component

A component of your own is a function that takes props and returns a tree of [built-in components](components.md). The [UI kit](ui.md)'s components are written the same way, so anything here also works for changing one you copied with `notcho add`. The design is in [ADR 0019](adr/0019-component-model.md).

## A function of props

Name it in PascalCase, type its props, and return JSX. A component that takes children types them as `Child`:

```tsx
import { type Child, Stack, Text } from "@notcho/sdk";

export function Labeled({ label, children }: { label: string; children?: Child }) {
  return (
    <Stack spacing={4}>
      <Text value={label} style="caption" color="secondary" />
      {children}
    </Stack>
  );
}
```

`ComponentProps<"Stack">` is the type of a built-in's props, so a component that wraps one can take all of them and pass them on:

```tsx
import { type ComponentProps, Stack } from "@notcho/sdk";

// A row with the spacing every row in the plugin uses; the caller's props win.
export const Row = (props: ComponentProps<"Stack">) => <Stack direction="row" spacing={8} align="center" {...props} />;
```

Every built-in takes the layout props (`padding`, `width`, `height`, `minWidth`, `maxWidth`, `grow`). Let yours take them too, and pass them to its outermost node, so `<Yours grow={1}>` works as it does on a `Stack`. `@notcho/ui` exports their type as `LayoutProps`.

## Hooks

A component keeps state with the [SDK's hooks](sdk.md): `useState`, `useReducer`, `useEffect`, `useRef`, `useMemo`, `useCallback`, `useStore` and `useContext`. Call them while rendering, at the top of the component, in the same order every time, never inside a condition or a loop: notcho matches each call to its state by its position, and a component that calls them in another order throws. The state belongs to that place in the tree, so two `CopyButton`s each have their own.

```tsx
import { Button, clipboard, useEffect, useState } from "@notcho/sdk";

export function CopyButton({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 2000);
    return () => clearTimeout(timer);
  }, [copied]);
  return <Button label={copied ? "Copied" : "Copy"} onPress={() => void clipboard.writeText(text).then(() => setCopied(true))} />;
}
```

The plugin using it needs the `clipboard.write` [permission](permissions.md).

## Context

When parts of one control are separate components, as the options of a group are, pass what they share through a context instead of through every prop. `createContext(default)` makes one; its `Provider` gives a value to everything inside it, and `useContext` reads the nearest one:

```tsx
import { type Child, createContext, Pressable, Stack, Text, useContext } from "@notcho/sdk";

const Selection = createContext<{ value: string; select: (value: string) => void } | undefined>(undefined);

export function Choices({ value, onChange, children }: { value: string; onChange: (value: string) => void; children?: Child }) {
  return (
    <Selection.Provider value={{ value, select: onChange }}>
      <Stack direction="row" spacing={4}>
        {children}
      </Stack>
    </Selection.Provider>
  );
}

export function Choice({ value, label }: { value: string; label: string }) {
  const group = useContext(Selection);
  if (!group) throw new Error("A Choice goes inside Choices");
  const selected = group.value === value;
  return (
    <Pressable
      onPress={() => group.select(value)}
      accessibilityRole="radio"
      accessibilityState={{ selected }}
      accessibilityLabel={label}
      minWidth={24}
      height={24}
    >
      <Text value={label} weight={selected ? "semibold" : "regular"} />
    </Pressable>
  );
}
```

A context reaches only the slot it is in: the compact slots and the panel each have their own tree. Share state between slots with a [store](sdk.md#state).

## Variants and the theme

Read colours, text styles, spacing and radii from the theme with `useTheme()` rather than writing them in, so the component follows a plugin's `ThemeProvider` like the kit's do. Map variant props to primitive props with `variants()`. The [UI kit](ui.md#theming) lists the tokens.

```tsx
import { type Child, Stack, Text } from "@notcho/sdk";
import { type LayoutProps, useTheme, variants } from "@notcho/ui";

const tag = variants({
  base: { direction: "row", align: "center" },
  variants: { size: { sm: { padding: 2 }, md: { padding: 4 } } },
  defaults: { size: "md" },
});

export interface TagProps extends LayoutProps {
  label: string;
  tone?: "accent" | "danger";
  size?: "sm" | "md";
}

export function Tag({ label, tone = "accent", size = "md", ...layout }: TagProps): Child {
  const t = useTheme();
  return (
    <Stack {...tag({ size })} radius={t.radius.full} background={t.colors[tone]} {...layout}>
      <Text value={label} style={t.text.caption.style} weight={t.text.caption.weight} color={t.colors.surface} />
    </Stack>
  );
}
```

`variants()` returns fixed props, so tokens that come from the theme go on the node beside them, as `radius` and `background` do here. An unknown variant or value fails to compile.

## Accessibility

VoiceOver reads the tree you return, so a component made of `Stack`s and a `Pressable` has to say what it is. The kit's components all follow these rules, and yours should too:

- Set `accessibilityRole` to what it acts as (`checkbox`, `radio`, `tab`, `link`, …) and `accessibilityState` to its state (`checked`, `selected`, `disabled`). A position or a value goes in `accessibilityValue`, such as `"2 of 3"`. [Components](components.md#props-every-component-takes) lists the roles.
- A control with no visible text takes a label as a required prop and passes it to `accessibilityLabel`, as `Spinner`'s `label` and `Avatar`'s `name` do.
- Mark decorative parts, such as an icon beside a label, `accessibilityHidden`.
- Make each thing you can press at least 24 pt each way (`minWidth` and `height`, or padding).
- Keep text at least 4.5:1 against what it is drawn on. The theme's `foreground` and `muted` are, on `surface` and `surfaceRaised`.

`@notcho/test`'s `accessibilityWarnings` lists every control VoiceOver has no name for, so a test can check there are none (below).

## Test it

Test a component through a plugin that shows it, with `@notcho/test` (see [Testing plugins](testing.md)). Say the plugin's panel shows `Choices` with a Day and a Week `Choice`; this test presses one and checks what VoiceOver gets:

```ts
import { expect, test } from "bun:test";
import { fileURLToPath } from "node:url";
import { render } from "@notcho/test";

const plugin = fileURLToPath(new URL("..", import.meta.url));

test("a choice is selected when pressed", async () => {
  const rendered = await render(plugin);
  await rendered.expand();
  await rendered.press(rendered.getByLabel("Week"));
  expect(rendered).toHaveNode({ type: "Pressable", props: { accessibilityLabel: "Week", accessibilityState: { selected: true } } });
  expect(rendered.accessibilityWarnings).toEqual([]);
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});
```

`rendered.errors` holds every frame the core refused, so a component that builds an invalid tree fails the test.

## Start from a kit component

To change how a kit component looks or works, copy it into your project and edit the copy:

```bash
notcho add chip
```

`src/components/ui/chip.tsx` is now yours. Import it from there (`import { Chip } from "./components/ui/chip.tsx"`); it still reads the theme and `variants()` from `@notcho/ui`. `notcho add chip --diff` later shows what changed upstream. [Own a component](ui.md#own-a-component) has the details.
