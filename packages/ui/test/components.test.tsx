import { Text } from "@notcho/sdk";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ColorName as ProtocolColorName } from "../../sdk/src/generated/protocol.ts";
import type { Node } from "../../sdk/src/protocol.ts";
import { builtIn, fakeHost } from "../../sdk/test/fake-host.ts";
import {
  Avatar,
  Badge,
  Card,
  Chip,
  type ColorName,
  Countdown,
  defaultTheme,
  InlineAlert,
  initials,
  Link,
  LiveDot,
  Section,
  Skeleton,
  Spinner,
  ThemeProvider,
  Toast,
} from "../src/index.ts";
import { bindHost, depth, find, nodes, PermissionNotDeclaredError, render, texts, warnings } from "./render.ts";

const t = defaultTheme;
const props = (node: Node | null | undefined) => node?.props as Record<string, unknown>;
/** A node's height on screen: its content box plus padding on both sides (§10.6). */
const outerHeight = (node: Node | null) => (props(node).height as number) + 2 * ((props(node).padding as number | undefined) ?? 0);

describe("Badge", () => {
  it("hides a count of 0 or less", () => {
    expect(render(() => <Badge value={0} />).tree).toBeNull();
    expect(render(() => <Badge value={-3} />).tree).toBeNull();
  });

  it("shows counts up to 99, then 99+", () => {
    expect(texts(render(() => <Badge value={1} />).tree)).toEqual(["1"]);
    expect(texts(render(() => <Badge value={99} />).tree)).toEqual(["99"]);
    expect(texts(render(() => <Badge value={100} />).tree)).toEqual(["99+"]);
    expect(texts(render(() => <Badge value={12_345} />).tree)).toEqual(["99+"]);
  });

  it("shows a label as it is, even an empty one", () => {
    expect(texts(render(() => <Badge value="New" />).tree)).toEqual(["New"]);
    expect(texts(render(() => <Badge value="" />).tree)).toEqual([""]);
    expect(texts(render(() => <Badge value="100" />).tree)).toEqual(["100"]);
  });

  it("fits a compact slot: no taller than the notch", () => {
    const { tree } = render(() => <Badge value={100} />);
    expect(outerHeight(tree)).toBeLessThanOrEqual(builtIn.notch?.height as number);
    expect(props(tree)).toMatchObject({ radius: t.radius.full, minWidth: props(tree).height });
  });

  it("fills with its tone's theme colour, danger by default", () => {
    expect(props(render(() => <Badge value={1} />).tree).background).toBe(t.colors.danger);
    expect(props(render(() => <Badge value={1} tone="success" />).tree).background).toBe(t.colors.success);
  });
});

describe("Chip", () => {
  it("is a static Stack without onPress: nothing to press or focus", () => {
    const { tree } = render(() => <Chip label="Work" />);
    expect(tree?.type).toBe("Stack");
    expect(nodes(tree).some((n) => n.type === "Pressable")).toBe(false);
    expect(texts(tree)).toEqual(["Work"]);
  });

  it("is a Pressable button with onPress, which a press calls", () => {
    const onPress = vi.fn();
    const chip = render(() => <Chip label="Work" onPress={onPress} />);
    expect(chip.tree?.type).toBe("Pressable");
    expect(props(chip.tree)).toMatchObject({ accessibilityRole: "button", accessibilityState: { selected: false } });
    chip.press(chip.tree as Node);
    expect(onPress).toHaveBeenCalledOnce();
    expect(warnings(chip.tree)).toEqual([]);
  });

  it("tells VoiceOver it is selected and fills with the accent", () => {
    const { tree } = render(() => <Chip label="Work" selected onPress={() => {}} />);
    expect(props(tree).accessibilityState).toEqual({ selected: true });
    expect(props(find(tree, "Stack")).background).toBe(t.colors.accent);
    expect(props(render(() => <Chip label="Work" />).tree).background).toBe(t.colors.surfaceRaised);
  });

  it("has a tap target of at least 24 pt", () => {
    expect(outerHeight(find(render(() => <Chip label="Work" onPress={() => {}} />).tree, "Stack") as Node)).toBeGreaterThanOrEqual(24);
  });

  it("hides its icon from VoiceOver", () => {
    const { tree } = render(() => <Chip label="Work" icon="star" />);
    expect(props(find(tree, "Icon"))).toMatchObject({ name: "star", accessibilityHidden: true });
  });
});

describe("layout props (§10.6), passed to each component's root", () => {
  const layout = { padding: 3, width: 90, height: 40, minWidth: 10, maxWidth: 200, grow: 1 };

  it("lets a card grow to fill its stack", () => {
    const { tree } = render(() => <Card grow={1} />);
    expect(props(tree).grow).toBe(1);
  });

  it("reach the root of every component, over its own", () => {
    const roots = [
      render(() => <Badge value={1} {...layout} />),
      render(() => <Chip label="a" {...layout} />),
      render(() => <Chip label="a" onPress={() => {}} {...layout} />),
      render(() => <Card {...layout} />),
      render(() => <Section title="a" {...layout} />),
      render(() => <Avatar name="a" {...layout} />),
      render(() => <Link href="https://notcho.dev" label="a" {...layout} />),
      render(() => <Spinner label="a" {...layout} />),
      render(() => <Countdown endsAt={0} {...layout} />),
      render(() => <InlineAlert title="a" {...layout} />),
      render(() => <Toast title="a" onDismiss={() => {}} {...layout} />),
      render(() => <Skeleton {...layout} />),
      render(() => <LiveDot label="a" {...layout} />),
    ];
    for (const { tree, unmount } of roots) {
      expect(props(tree)).toMatchObject(layout);
      unmount();
    }
  });

  it("are typed: only §10.6's (tsc in bun run check)", () => {
    // @ts-expect-error not a layout prop
    const card = <Card spacing={4} />;
    // @ts-expect-error grow is a number
    const badge = <Badge value={1} grow="1" />;
    expect([card, badge]).toHaveLength(2);
  });
});

describe("Card and Section", () => {
  it("draws a raised card by default, and an outlined one", () => {
    const raised = render(() => (
      <Card>
        <Text value="a" />
      </Card>
    )).tree;
    expect(props(raised)).toMatchObject({ background: t.colors.surfaceRaised, radius: t.radius.lg, padding: t.space.lg });
    expect(props(raised).borderWidth).toBeUndefined();
    expect(texts(raised)).toEqual(["a"]);
    const outline = render(() => <Card variant="outline" />).tree;
    expect(props(outline)).toMatchObject({ background: t.colors.surface, borderColor: t.colors.border, borderWidth: 1 });
  });

  it("gives a section a header VoiceOver announces as one, above its card", () => {
    const { tree } = render(() => (
      <Section title="Today">
        <Text value="Stand-up" />
      </Section>
    ));
    expect(props(find(tree, "Text"))).toMatchObject({ value: "Today", accessibilityRole: "header" });
    expect(texts(tree)).toEqual(["Today", "Stand-up"]);
    expect(tree?.children?.[1]?.props).toMatchObject({ background: t.colors.surfaceRaised });
  });
});

describe("Avatar", () => {
  it("takes the initials of the first and last words", () => {
    expect(initials("Ada King Lovelace")).toBe("AL");
    expect(initials("  grace   hopper ")).toBe("GH");
  });

  it("takes one initial from a one-word name and none from an empty one", () => {
    expect(initials("Ada")).toBe("A");
    expect(initials("")).toBe("");
    expect(initials("   ")).toBe("");
  });

  it("keeps right-to-left names in logical order and whole code points", () => {
    expect(initials("محمد علي")).toBe("مع");
    expect(initials("שרה כהן")).toBe("שכ");
    expect(initials("😀 Smile")).toBe("😀S");
  });

  it("draws the initials under the image, so they show until it loads and if it fails", () => {
    const { tree } = render(() => <Avatar name="Ada Lovelace" src="https://example.com/ada.png" />);
    expect(tree?.type).toBe("Overlay");
    expect(tree?.children?.map((n) => n.type)).toEqual(["Text", "Image"]);
    expect(props(tree?.children?.[0])).toMatchObject({ value: "AL", accessibilityHidden: true });
    expect(props(tree?.children?.[1])).toMatchObject({ src: "https://example.com/ada.png", fit: "cover", accessibilityHidden: true });
  });

  it("is one image VoiceOver reads by the name", () => {
    const { tree } = render(() => <Avatar name="Ada Lovelace" />);
    expect(props(tree)).toMatchObject({ accessibilityRole: "image", accessibilityValue: "Ada Lovelace", radius: t.radius.full });
    expect(tree?.children?.map((n) => n.type)).toEqual(["Text"]);
  });

  it("shows a person icon for an empty name", () => {
    const { tree } = render(() => <Avatar name="" />);
    expect(props(find(tree, "Icon"))).toMatchObject({ name: "user", accessibilityHidden: true });
    expect(texts(tree)).toEqual([]);
  });

  it("comes in the theme's control sizes", () => {
    expect(props(render(() => <Avatar name="A" />).tree)).toMatchObject({ width: t.size.control.md, height: t.size.control.md });
    expect(props(render(() => <Avatar name="A" size="sm" />).tree)).toMatchObject({ width: t.size.control.sm });
  });
});

describe("Link", () => {
  let fake = fakeHost();
  beforeEach(() => {
    fake = fakeHost();
    bindHost(fake.host);
  });

  it("opens an https: or mailto: URL when pressed", async () => {
    for (const href of ["https://notcho.dev", "mailto:hi@notcho.dev?subject=Hi"] as const) {
      const link = render(() => <Link href={href} label="Site" />);
      link.press(link.tree as Node);
    }
    await Promise.resolve();
    expect(fake.calls).toEqual([
      ["openUrl", "https://notcho.dev"],
      ["openUrl", "mailto:hi@notcho.dev?subject=Hi"],
    ]);
  });

  it("is a link VoiceOver reads by its text, in the accent", () => {
    const { tree } = render(() => <Link href="https://notcho.dev" label="Docs" />);
    expect(tree?.type).toBe("Pressable");
    expect(props(tree).accessibilityRole).toBe("link");
    expect(props(find(tree, "Text"))).toMatchObject({ value: "Docs", color: t.colors.accent });
    expect(warnings(tree)).toEqual([]);
  });

  it("has a tap target of at least 24 pt", () => {
    const inner = find(render(() => <Link href="https://notcho.dev" label="a" />).tree, "Stack");
    expect(props(inner)).toMatchObject({ height: 24, minWidth: 24, justify: "center" });
  });

  it("catches a refused open (denied, or outside the gesture window), giving it to onError", async () => {
    fake.reject("openUrl", "PermissionDeniedError");
    const errors: unknown[] = [];
    const link = render(() => <Link href="https://notcho.dev" label="a" onError={(e) => errors.push(e)} />);
    await link.press(link.tree as Node);
    expect(errors).toHaveLength(1);
    expect((errors[0] as Error).name).toBe("PermissionDeniedError");
  });

  it("without onError, drops a refused open rather than leaving an unhandled rejection", async () => {
    fake.reject("openUrl", "GestureRequiredError");
    const link = render(() => <Link href="https://notcho.dev" label="a" />);
    await expect(link.press(link.tree as Node)).resolves.toBeUndefined();
  });

  it("refuses any other URL with a message saying what it takes", () => {
    for (const href of ["http://notcho.dev", "javascript:alert(1)", "HTTPS://notcho.dev", "https:notcho.dev", "x https://notcho.dev", ""]) {
      expect(() => render(() => <Link href={href as "https://x"} label="x" />)).toThrow(
        `Link takes an https:// or mailto: URL, not ${JSON.stringify(href)}.`,
      );
    }
  });

  it("refuses another scheme at compile time (tsc in bun run check)", () => {
    // @ts-expect-error http: is not allowed
    const http = <Link href="http://notcho.dev" label="x" />;
    // @ts-expect-error a label is required
    const unlabelled = <Link href="https://notcho.dev" />;
    expect([http, unlabelled]).toHaveLength(2);
  });

  it("says the openUrl permission is missing when the manifest lacks it", () => {
    bindHost(fakeHost({ declared: [] }).host);
    const link = render(() => <Link href="https://notcho.dev" label="Docs" />);
    expect(() => link.press(link.tree as Node)).toThrow(PermissionNotDeclaredError);
    expect(() => link.press(link.tree as Node)).toThrow("add `openUrl` to permissions in notcho.json");
  });
});

describe("Spinner", () => {
  it("is an indeterminate ring VoiceOver reads as a progress bar with its label", () => {
    const { tree } = render(() => <Spinner label="Loading" />);
    expect(tree?.type).toBe("ProgressRing");
    expect(props(tree)).toEqual({
      size: t.size.icon.md,
      color: t.colors.muted,
      accessibilityRole: "progressbar",
      accessibilityValue: "Loading",
    });
    expect(props(render(() => <Spinner label="Loading" size="lg" />).tree).size).toBe(t.size.icon.lg);
  });

  it("needs a label at compile time (tsc in bun run check)", () => {
    // @ts-expect-error a spinner has no visible text, so it needs a label
    const unlabelled = <Spinner />;
    expect(unlabelled).toBeTruthy();
  });
});

describe("Countdown", () => {
  const NOW = 1_000_000;
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(NOW);
  });
  afterEach(() => vi.useRealTimers());

  const timer = (tree: Node | null) => props(find(tree, "DateText"));

  it("is a host-drawn timer counting down to endsAt, with its label", () => {
    const { tree } = render(() => <Countdown endsAt={NOW + 300_000} label="Focus" />);
    expect(timer(tree)).toMatchObject({ date: NOW + 300_000, style: "timer", countsDown: true, color: t.colors.foreground });
    expect(texts(tree)).toEqual(["Focus"]);
    expect(texts(render(() => <Countdown endsAt={NOW + 1} />).tree)).toEqual([]);
  });

  it("changes tone once at the threshold, with no render each second", () => {
    const countdown = render(() => <Countdown endsAt={NOW + 120_000} warnWithin={30_000} />);
    vi.advanceTimersByTime(89_999);
    expect(countdown.updates).toBe(0);
    vi.advanceTimersByTime(1);
    expect(countdown.updates).toBe(1);
    expect(timer(countdown.rerender()).color).toBe(t.colors.warning);
    vi.advanceTimersByTime(600_000);
    expect(countdown.updates).toBe(1);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("warns a minute before zero by default", () => {
    const early = render(() => <Countdown endsAt={NOW + 60_001} />);
    expect(timer(early.tree).color).toBe(t.colors.foreground);
    expect(vi.getTimerCount()).toBe(1);
    early.unmount();
    expect(timer(render(() => <Countdown endsAt={NOW + 60_000} />).tree).color).toBe(t.colors.warning);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("warns again after endsAt moves on past a warning", () => {
    let endsAt = NOW + 60_000;
    const countdown = render(() => <Countdown endsAt={endsAt} />);
    endsAt = NOW + 120_000;
    expect(timer(countdown.rerender()).color).toBe(t.colors.foreground);
    vi.advanceTimersByTime(60_000);
    expect(countdown.updates).toBe(1);
    expect(timer(countdown.rerender()).color).toBe(t.colors.warning);
    endsAt = NOW + 180_000;
    expect(timer(countdown.rerender()).color).toBe(t.colors.foreground);
    vi.advanceTimersByTime(60_000);
    expect(countdown.updates).toBe(2);
  });

  it("at or past zero shows the warning tone at once and sets no timer", () => {
    for (const endsAt of [NOW, NOW - 5_000]) {
      const countdown = render(() => <Countdown endsAt={endsAt} />);
      expect(timer(countdown.tree)).toMatchObject({ date: endsAt, countsDown: true, color: t.colors.warning });
      expect(vi.getTimerCount()).toBe(0);
    }
  });

  it("moves its timer when endsAt changes, and clears it on unmount", () => {
    let endsAt = NOW + 120_000;
    const countdown = render(() => <Countdown endsAt={endsAt} />);
    endsAt = NOW + 600_000;
    countdown.rerender();
    vi.advanceTimersByTime(120_000);
    expect(countdown.updates).toBe(0);
    expect(vi.getTimerCount()).toBe(1);
    countdown.unmount();
    expect(vi.getTimerCount()).toBe(0);
  });
});

describe("InlineAlert and Toast", () => {
  it("shows its tone's icon and colour, hiding the icon from VoiceOver", () => {
    const tones = { info: "info", success: "check-circle", warning: "alert", danger: "x-circle" } as const;
    for (const [tone, icon] of Object.entries(tones) as [keyof typeof tones, string][]) {
      const { tree } = render(() => <InlineAlert tone={tone} title="Saved" />);
      expect(props(find(tree, "Icon"))).toMatchObject({ name: icon, color: t.colors[tone], accessibilityHidden: true });
      expect(props(tree).borderColor).toBe(t.colors[tone]);
    }
    expect(props(find(render(() => <InlineAlert title="Saved" />).tree, "Icon")).name).toBe("info");
  });

  it("is announced as an alert, its action left a separate button", () => {
    const onPress = vi.fn();
    const alert = render(() => <InlineAlert tone="danger" title="Sync failed" message="No network" action={{ label: "Retry", onPress }} />);
    const text = alert.tree?.children?.[1];
    expect(props(text).accessibilityRole).toBe("alert");
    expect(texts(text as Node)).toEqual(["Sync failed", "No network"]);
    const button = find(alert.tree, "Button");
    expect(props(button)).toMatchObject({ label: "Retry", variant: "plain", height: 24, minWidth: 24 });
    alert.press(button);
    expect(onPress).toHaveBeenCalledOnce();
    expect(warnings(alert.tree)).toEqual([]);
  });

  describe("Toast", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it("is an inline alert that dismisses itself after 4 s by default", () => {
      const onDismiss = vi.fn();
      const toast = render(() => <Toast title="Copied" tone="success" onDismiss={onDismiss} />);
      expect(texts(toast.tree)).toEqual(["Copied"]);
      vi.advanceTimersByTime(3_999);
      expect(onDismiss).not.toHaveBeenCalled();
      vi.advanceTimersByTime(1);
      expect(onDismiss).toHaveBeenCalledOnce();
    });

    it("keeps its timer across renders and calls the latest onDismiss", () => {
      const calls: string[] = [];
      let name = "first";
      const toast = render(() => <Toast title="Copied" duration={1_000} onDismiss={() => calls.push(name)} />);
      vi.advanceTimersByTime(600);
      name = "second";
      toast.rerender();
      vi.advanceTimersByTime(400);
      expect(calls).toEqual(["second"]);
    });

    it("starts its timer again when duration changes", () => {
      const onDismiss = vi.fn();
      let duration = 1_000;
      const toast = render(() => <Toast title="Copied" duration={duration} onDismiss={onDismiss} />);
      vi.advanceTimersByTime(900);
      duration = 2_000;
      toast.rerender();
      vi.advanceTimersByTime(1_999);
      expect(onDismiss).not.toHaveBeenCalled();
      vi.advanceTimersByTime(1);
      expect(onDismiss).toHaveBeenCalledOnce();
    });

    it("clears its timer on unmount, so onDismiss never runs", () => {
      const onDismiss = vi.fn();
      const toast = render(() => <Toast title="Copied" duration={1_000} onDismiss={onDismiss} />);
      toast.unmount();
      expect(vi.getTimerCount()).toBe(0);
      vi.advanceTimersByTime(5_000);
      expect(onDismiss).not.toHaveBeenCalled();
    });
  });
});

describe("Skeleton", () => {
  it("is a themed block that shimmers, which VoiceOver skips", () => {
    const { tree } = render(() => <Skeleton width={120} />);
    expect(props(tree)).toEqual({
      width: 120,
      height: t.size.icon.md,
      radius: t.radius.sm,
      background: t.colors.surfaceRaised,
      animation: "shimmer",
      accessibilityHidden: true,
    });
    expect(props(render(() => <Skeleton width={40} height={40} radius={t.radius.full} />).tree)).toMatchObject({ height: 40, radius: 999 });
  });
});

describe("LiveDot", () => {
  it("is a pulsing dot in its tone, read as an image with its label", () => {
    const { tree } = render(() => <LiveDot label="Recording" />);
    expect(tree?.type).toBe("Icon");
    expect(props(tree)).toEqual({
      name: "circle-filled",
      size: t.size.icon.sm,
      color: t.colors.danger,
      animation: "pulse",
      accessibilityRole: "image",
      accessibilityValue: "Recording",
    });
    expect(props(render(() => <LiveDot label="Live" tone="success" />).tree).color).toBe(t.colors.success);
  });

  it("needs a label at compile time (tsc in bun run check)", () => {
    // @ts-expect-error a dot has no text, so it needs a label
    const unlabelled = <LiveDot />;
    expect(unlabelled).toBeTruthy();
  });
});

it("every component reads the nearest theme", () => {
  const { tree } = render(() => (
    <ThemeProvider theme={{ colors: { accent: "purple", danger: "pink" } }}>
      <Card>
        <Badge value={2} />
        <Link href="https://notcho.dev" label="Docs" />
      </Card>
    </ThemeProvider>
  ));
  expect(props(find(tree, "Stack")?.children?.[0]).background).toBe("pink");
  expect(props(find(find(tree, "Pressable") as Node, "Text")).color).toBe("purple");
});

it("every component at its largest stays far within the §10.2 limits of 2,000 nodes and depth 32", () => {
  vi.useFakeTimers();
  const long = "x".repeat(200);
  const { tree } = render(() => (
    <Section title={long}>
      <Badge value={1_000} />
      <Chip label={long} icon="star" selected onPress={() => {}} />
      <Avatar name={long} src="https://example.com/a.png" />
      <Link href="https://notcho.dev" label={long} />
      <Spinner label={long} />
      <Countdown endsAt={Date.now() + 1} label={long} />
      <InlineAlert tone="danger" title={long} message={long} action={{ label: "Retry", onPress: () => {} }} />
      <Toast title={long} message={long} action={{ label: "Undo", onPress: () => {} }} onDismiss={() => {}} />
      <Skeleton width={100} />
      <LiveDot label="Recording" />
    </Section>
  ));
  vi.useRealTimers();
  // Section 3, Badge 2, Chip 4, Avatar 3, Link 3, Spinner 1, Countdown 3, each alert 6, Skeleton 1, LiveDot 1; deepest: an alert in the card.
  expect(nodes(tree as Node)).toHaveLength(33);
  expect(depth(tree as Node)).toBe(5);
  expect(warnings(tree)).toEqual([]);
});

it("ColorName is exactly notcho-protocol's colour names, so they can't drift (tsc in bun run check)", () => {
  // The protocol's ColorName is generated from Color::NAMES; tsc fails here if either list gains or loses a name.
  type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
  const same: Same<ColorName, ProtocolColorName> = true;
  expect(same).toBe(true);
});
