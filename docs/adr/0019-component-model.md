# 0019. Component model: a few native primitives, an ejectable component kit

- **Status:** Accepted
- **Date:** 2026-12-24
- **Ticket:** NOT-397 (T-1110)

## Context

A plugin draws with the 15 built-in components of spec §10.5. Each is a protocol node that the core checks (§10.2) and every host must draw: SwiftUI on macOS, the web renderer in the simulator, and later Windows and Linux. 1.0.0 freezes the component set and protocol v1 (§21, NOT-183 T-2008). After that, changes are additive only, and a plugin must check `ctx.supports()` before it uses one.

Users want three things:

1. More first-party components out of the box.
2. An easy way to write their own components.
3. An easy way to change the prebuilt ones.

We looked at how other toolkits ship components:

- **React Native** has a small core of host components (View, Text, Image, TextInput, Pressable, ScrollView, Switch, FlatList, ActivityIndicator, Modal). Everything richer is JavaScript built from them or comes from community packages ([components and APIs](https://reactnative.dev/docs/components-and-apis)).
- **Expo UI** maps components one to one onto SwiftUI and Jetpack Compose (Gauge, Picker, Menu, SegmentedButton, BottomSheet…). It needs a `Host` wrapper, and layout differs per platform ([Expo UI](https://docs.expo.dev/versions/latest/sdk/ui/)). This shows the cost of making every control native: the catalogue becomes per platform.
- **Flutter** draws everything itself. Material and Cupertino are libraries of widgets made from a few primitives ([Material](https://docs.flutter.dev/ui/widgets/material), [Cupertino](https://docs.flutter.dev/ui/widgets/cupertino)). One `ThemeData` (`colorScheme`, `textTheme`) is read through `Theme.of(context)`, and a `Theme` widget overrides it for a subtree with `copyWith` ([themes](https://docs.flutter.dev/cookbook/design/themes)).
- **SwiftUI** has a large set of native views and controls, and styles them with modifiers and `*Style` protocols ([views and controls](https://developer.apple.com/documentation/swiftui/views-and-controls)).
- **shadcn/ui** is "not a component library". Its CLI `add` copies a component's source into the project, so the user owns it and can edit it; a registry describes each component and what it depends on ([docs](https://ui.shadcn.com/docs), [CLI](https://ui.shadcn.com/docs/cli)).

What notcho already has (read from `packages/sdk/src`):

- **Function components already work.** `FunctionComponent<P>` is exported. The reconciler expands plugin functions and keeps hook state per position and key (§11.8). `useState`, `useEffect`, `useRef`, `useMemo`, `useCallback` and `useStore` exist, and `ComponentProps<"Stack">` types a built-in's props.
- **Gaps that block a component kit:**
  - **No context** (`createContext` and `useContext`). A theme, a `RadioGroup`'s selection or a `Tabs` controller has to be passed down by hand through every level.
  - **No box styling.** Only `Image` takes `radius`. No component takes a background, a border or opacity, so a Card, Badge, Chip, Avatar or Skeleton can't be built from primitives.
  - **No pressable container.** `Button` takes only a `label` and an `icon`. A Chip, Checkbox, segment, tab or list row that responds to a press can't be composed.
  - **No accessibility role or state.** VoiceOver can't announce a composed checkbox as a checked checkbox, or a segment as selected.

## Decision

We will split components into two layers.

### 1. Native primitives

Native primitives are protocol nodes and props. Every host draws them, the core checks them, and they are frozen at 1.0. We keep this set small and choose each one for one of three reasons:

- it needs the platform (text input, sliders, system menus);
- it needs per-frame drawing a plugin can't do (charts, marquee scrolling, host-timed text);
- it is a building block that composed components need.

Before the 1.0 freeze we add:

- **Box style props** on `Stack` and `Overlay`:
  - `background` (a colour);
  - `radius` (≥ 0);
  - `borderColor` and `borderWidth` (≥ 0);
  - `opacity` (0–1), which also applies to every leaf.

  These are props, not new nodes. An older core drops an unknown prop with a warning (§10.2), so a newer plugin still renders on an older host, only without the styling.
- **`Pressable`**: an interactive container (children, `onPress`, `disabled`, `accessibilityLabel`). It draws no style of its own beyond a hover and press highlight. This is React Native's `Pressable` and Flutter's `InkWell`/`GestureDetector`. It works in the expanded slot only, like the other controls.
- **Accessibility props** on every component:
  - `accessibilityRole`: `button`, `checkbox`, `radio`, `tab`, `link`, `header`, `image`, `progressbar`, `adjustable`, `alert`;
  - `accessibilityState`: `{ selected?, checked?, disabled? }`;
  - `accessibilityValue` (a string).

  Composed components set these by default.

After 1.0, each gated by `ctx.supports("component.<Name>")`, we add:

- `Sparkline` (an array of numbers drawn as a line or bars; SwiftUI Charts or a `Path`, and SVG in the simulator);
- a `marquee` prop on `Text` for ticker text;
- `Menu`, a native popup menu with items as children;
- an `animation` hint (for example `shimmer`, `pulse`) for Skeleton and live indicators.

Each one costs:

- a variant in `notcho-protocol`, its generated TS, Swift and schema;
- one renderer entry per host, with web and SwiftUI snapshots;
- a parity row in `docs/parity.md`;
- a corpus case for forward compatibility.

### 2. Composed components

Composed components ship in a new package, **`@notcho/ui`**. They are TSX function components built only from primitives, so they cost no protocol change, render the same on every host, and can be released at any time. They are themeable and can be ejected.

**Theme.** `@notcho/ui` exports:

- `defaultTheme`;
- `createTheme(overrides)`, a deep merge;
- `<ThemeProvider theme>`, which overrides the theme for a subtree like Flutter's `Theme` (a plugin wraps its slots, or one subtree);
- `useTheme()`.

The theme tokens are:

- `colors`: semantic names (`foreground`, `muted`, `subtle`, `accent`, `surface`, `surfaceRaised`, `border`, `success`, `warning`, `danger`, `info`). Each maps to a wire colour (a §10.5 name or hex), so the host still resolves system colours.
- `text`: roles mapped onto the §10.5 `Text` styles and weights. There is no free font size on the wire, which keeps the type native and Dynamic Type ready.
- `space`: `xs` 2, `sm` 4, `md` 8, `lg` 12, `xl` 16.
- `radius`: `sm` 4, `md` 8, `lg` 12, `full` 999.
- `size`: icon and control sizes.

Tokens are plain numbers and strings that resolve in the sandbox before a frame is sent, so the theme adds nothing to the protocol.

The notch is always dark (§10.5), so `defaultTheme` is dark. A theme may also carry a `light` set, which a future light panel would read through `useColorScheme()`. Until that exists, the hook always returns `dark`.

**Variants.** A tiny typed `variants()` helper in `@notcho/ui` maps variant props to primitive props. It is like `cva` from the shadcn world, minus CSS: `const badge = variants({ base, variants: { tone: { accent: {...}, danger: {...} } }, defaults })`. Each component takes:

- a `variant` and/or `tone`;
- a `size` (`sm`, `md`);
- the layout props of §10.6, passed straight through.

Prop names match the primitives (`color`, `background`, `radius`, `padding`), so a user learns one vocabulary.

**Eject.** `notcho add <component…>` copies a component's source from the installed `@notcho/ui` into the project's `src/components/ui/<name>.tsx`. It rewrites relative imports to `@notcho/ui` (theme, `variants`), so the copy compiles at once, and it copies the internal components that one uses. After that the user owns the file; their imports point at it, and upgrading `@notcho/ui` never changes it.

- The registry is the npm package itself: `src/` is published, plus a `registry.json` of names, files and dependencies. `add` needs no network, which fits a sandboxed, local-first tool.
- `--dry-run` lists the files, `--overwrite` replaces existing ones, and `--diff` shows what upstream changed since the copy. Each copy carries a header comment naming its `@notcho/ui` version.

**Your own component.** A user's own component is a plain function component with hooks, exactly like a `@notcho/ui` one:

```tsx
import { Pressable, Stack, Text } from "@notcho/sdk";
import { useTheme } from "@notcho/ui";

export function Pill({ label, onPress }: { label: string; onPress: () => void }) {
  const t = useTheme();
  return (
    <Pressable onPress={onPress} accessibilityRole="button" accessibilityLabel={label}>
      <Stack padding={t.space.sm} background={t.colors.surfaceRaised} radius={t.radius.full}>
        <Text style={t.text.label.style}>{label}</Text>
      </Stack>
    </Pressable>
  );
}
```

To make this easy, the SDK adds:

- `createContext`, `useContext` and `useReducer`, on the same hook rules (§11.8);
- the existing `ComponentProps<T>`, documented for wrapping a built-in;
- a "write a component" guide.

`@notcho/test` already renders a component to its tree, so a component is tested like a plugin.

**Accessibility defaults.** Every composed component:

- sets `accessibilityRole` and `accessibilityState`;
- requires an `accessibilityLabel` when it has no visible text (the types enforce it, as `Button` does today);
- marks decorative parts `accessibilityHidden`;
- has a tap target of at least 24 pt in the expanded slot;
- uses theme colours whose contrast is at least 4.5:1 against `surface` (checked by a unit test over `defaultTheme`).

### What lands before the freeze

**Before 1.0** (it changes protocol v1 or SDK 1.0 API):

- the box style props;
- `Pressable`;
- the accessibility props;
- `createContext`, `useContext` and `useReducer`;
- the theme API, the token names and `variants()` (public API of `@notcho/ui` 1.0);
- `notcho add`;
- the first two composed groups (basics and selection controls), which prove the primitives are enough;
- the simulator gallery;
- the docs.

**After 1.0** (additive):

- `Sparkline`, `marquee`, `Menu` and `animation`, each behind `ctx.supports()`;
- the notch widgets group (Gauge, MediaControls, Grid, Stat);
- any further composed component, released in `@notcho/ui` minors.

[docs/components-roadmap.md](../components-roadmap.md) lists every candidate.

## Alternatives considered

- **Make every component native, as Expo UI does.** Every new component would cost a protocol variant, a renderer per host (macOS now; Windows and Linux later), snapshots, and a frozen API that can't change after 1.0. Users couldn't edit any of them. Rejected, except for the few that really need the platform.
- **Ship composed components as a closed library with style props only, without eject.** Customising would stop at the props we foresaw. shadcn's copy-the-source model solves this, and it costs us only a file copy. Rejected.
- **CSS-like `style` objects as in React Native.** These would make the wire props open-ended and harder to check (§10.2), and a shared stylesheet duplicates the theme. Rejected. Typed props and tokens keep checking strict.
- **A remote registry, as in shadcn.** It would need network access from the CLI and a hosted service, and adds a supply-chain surface. Rejected for now. The package is the registry, and a URL source can be added later.
- **A theme in the manifest, applied by the host.** The host would have to know token names, which is protocol cost for something the sandbox can resolve. Rejected.

## Consequences

- Protocol v1 gets the box style props, `Pressable` and the accessibility props. These change spec §10.4–§10.6 and §19, `notcho-protocol`, both renderers, snapshots, `docs/components.md` and `docs/parity.md`. They must land before NOT-183 (T-2008), which they now block.
- The SDK gets context and `useReducer` (§11.4, §11.8). A new package, `@notcho/ui`, is added to §11, §22 (npm packages) and the release pipeline. The CLI gets `add` (§16).
- Composed components can grow after 1.0 without protocol changes. New native primitives stay rare and are always gated with `supports`.
- Frame size grows a little, since composed components add `Stack` and `Pressable` nodes. The §10.2 node and depth limits (2,000 nodes, depth 32) leave room. The gallery ticket checks the largest component tree against them.
- Ejected copies don't get upstream fixes. `notcho add --diff` makes them visible.
- Follow-up tickets: T-1110a to T-1110o, in module M7.

## What shipped

Before 1.0, as decided, with these differences:

- **Primitives** (T-1110b–T-1110d): the box style props on `Stack` and `Overlay`; `opacity` on every component, not only the boxes; `Pressable`; and `accessibilityRole`, `accessibilityState` and `accessibilityValue` on every component. There are now 16 built-in components ([Components](../components.md)).
- **SDK** (T-1110a): `createContext`, `useContext` and `useReducer`.
- **`@notcho/ui`** (T-1110e, T-1110g, T-1110h): the theme, `ThemeProvider`, `useTheme`, `createTheme`, `useColorScheme` and `variants()`, and 16 components: `Badge`, `Chip`, `Card`, `Section`, `Avatar`, `Link`, `Spinner`, `Countdown`, `InlineAlert`, `Toast`, `Skeleton`, `Checkbox`, `RadioGroup` with `Radio`, `SegmentedControl`, `Stepper` and `Tabs` ([UI kit](../ui.md)). A theme has no `light` set yet: `useColorScheme()` returns `dark`, and the set comes with a light panel. `Tabs` has no page dots.
- **`notcho add`** (T-1110f) with `--dry-run`, `--overwrite` and `--diff`, reading `registry.json` from the installed package.
- **The gallery** (T-1110i), `examples/gallery`, with some of its trees in the render corpus. Its largest page is 98 nodes, depth 9, far within the §10.2 limits.
- **The docs** (T-1110j): [Components](../components.md), [UI kit](../ui.md) and [Write a component](../write-a-component.md). `verify-gates` type-checks every `tsx` sample in `docs/` against the SDK and `@notcho/ui`.

The post-1.0 items are still planned in [the roadmap](../components-roadmap.md).
