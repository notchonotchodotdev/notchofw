import { expect, test } from "bun:test";
import { fileURLToPath } from "node:url";
import { type Rendered, render } from "@notcho/test";

// The views to the approved design (NOT-155): each state of the compact slots, the panel and the settings.
const plugin = fileURLToPath(new URL("..", import.meta.url));
const ID = "dev.notcho.examples.focus";
const MINUTE = 60_000;
const RENDER_MS = 4;
const COLOURS = { focus: "#FFB547", shortBreak: "#6EE7A0", longBreak: "#7AB8FF", idle: "#8E8E93" };

type Node = { type: string; props: Record<string, unknown>; children?: Node[] };

/** Every node of `type` in a slot's tree, depth first. */
function all(rendered: Rendered, slot: "compactLeading" | "compactTrailing" | "expanded", type: string): Node[] {
  const walk = (node: Node | null | undefined): Node[] =>
    node ? [...(node.type === type ? [node] : []), ...(node.children ?? []).flatMap(walk)] : [];
  return walk(rendered.getTree(slot) as Node | null);
}

const compact = (rendered: Rendered) => ({
  leading: rendered.getTree("compactLeading")?.props,
  trailing: rendered.getTree("compactTrailing") as Node | null,
});

/** The ring, the panel's only `ProgressRing`. */
function ring(rendered: Rendered) {
  const rings = all(rendered, "expanded", "ProgressRing");
  expect(rings).toHaveLength(1);
  return rings[0]?.props;
}

/** The dots, circle icons: 1 filled (a session done), 0 not. */
const dots = (rendered: Rendered) =>
  all(rendered, "expanded", "Icon")
    .filter((node) => String(node.props.name).startsWith("circle"))
    .map((node) => (node.props.name === "circle-filled" ? 1 : 0));

/** The dots' colour, one per dot. */
const dotColours = (rendered: Rendered) =>
  all(rendered, "expanded", "Icon")
    .filter((node) => String(node.props.name).startsWith("circle"))
    .map((node) => node.props.color);

const text = (rendered: Rendered, value: string) => rendered.getByText(value).node.props;

/** The panel's texts: a countdown's is also beside the notch, so `getByText` would find two. */
const panelTexts = (rendered: Rendered) => all(rendered, "expanded", "Text").map((node) => node.props.value);

const stored = (timer: object) => ({ storage: { [ID]: { timer } } });

async function open(options: Parameters<typeof render>[1] = {}) {
  const rendered = await render(plugin, options);
  await rendered.expand();
  return rendered;
}

async function done(rendered: Rendered) {
  expect(rendered.errors).toEqual([]);
  expect(rendered.accessibilityWarnings).toEqual([]);
  await rendered.unmount();
}

test("compact while idle: a grey timer and the whole session", async () => {
  const rendered = await render(plugin);
  expect(compact(rendered).leading).toMatchObject({ name: "timer", color: COLOURS.idle });
  expect(compact(rendered).trailing).toMatchObject({ type: "Text", props: { value: "25:00", color: COLOURS.idle, tabularDigits: true } });
  await done(rendered);
});

test("compact while focusing: an amber timer and a live countdown to the end", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Start"));
  expect(compact(rendered).leading).toMatchObject({ name: "timer", color: COLOURS.focus });
  expect(compact(rendered).trailing).toMatchObject({
    type: "DateText",
    props: { style: "timer", date: 25 * MINUTE, countsDown: true, weight: "medium", color: COLOURS.focus },
  });
  await done(rendered);
});

test("compact on a break: a cup in the break's colour", async () => {
  const short = await render(
    plugin,
    stored({ phase: "shortBreak", cycle: 1, endsAt: 5 * MINUTE, remaining: 5 * MINUTE, length: 5 * MINUTE }),
  );
  expect(compact(short).leading).toMatchObject({ name: "coffee", color: COLOURS.shortBreak });
  await done(short);
  const long = await render(
    plugin,
    stored({ phase: "longBreak", cycle: 4, endsAt: 15 * MINUTE, remaining: 15 * MINUTE, length: 15 * MINUTE }),
  );
  expect(compact(long).leading).toMatchObject({ name: "coffee", color: COLOURS.longBreak });
  await done(long);
});

test("compact while paused: a pause glyph and the time left, still", async () => {
  const rendered = await render(
    plugin,
    stored({ phase: "work", cycle: 0, endsAt: null, remaining: 12 * MINUTE + 34_000, length: 25 * MINUTE }),
  );
  expect(compact(rendered).leading).toMatchObject({ name: "pause", color: COLOURS.focus });
  expect(compact(rendered).trailing).toMatchObject({ type: "Text", props: { value: "12:34" } });
  await done(rendered);
});

test("expanded while idle: ready to focus, a full grey ring, Start", async () => {
  const rendered = await open();
  expect(text(rendered, "Ready to focus")).toMatchObject({ color: COLOURS.idle });
  expect(panelTexts(rendered)).toContain("25:00");
  expect(() => rendered.getByText("25 min")).not.toThrow();
  expect(ring(rendered)).toMatchObject({ value: 1, color: COLOURS.idle });
  expect(dots(rendered)).toEqual([0, 0, 0, 0]);
  expect(dotColours(rendered)).toEqual(Array(4).fill(COLOURS.idle));
  expect(() => rendered.getByText("0 of 4 before the long break")).not.toThrow();
  expect(all(rendered, "expanded", "Text").find((node) => node.props.value === "25:00")?.props).toMatchObject({
    style: "largeTitle",
    weight: "semibold",
    color: COLOURS.idle,
    tabularDigits: true,
  });
  // The primary action takes the phase's colour, even before the phase starts.
  expect(rendered.getByText("Start").node.props).toMatchObject({ variant: "primary", color: COLOURS.focus });
  expect(rendered.getByText("Skip").node.props).toMatchObject({ variant: "plain" });
  expect(rendered.getByText("Reset").node.props).toMatchObject({ variant: "plain" });
  expect(rendered.getByLabel("Settings").node.props).toMatchObject({ icon: "settings" });
  await done(rendered);
});

test("expanded while focusing: the ring empties as time passes", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Start"));
  expect(text(rendered, "Focus")).toMatchObject({ color: COLOURS.focus });
  expect(() => rendered.getByText("left")).not.toThrow();
  // Styled as the stopped countdown is, its digits tabular (DateText's default).
  expect(all(rendered, "expanded", "DateText")[0]?.props).toMatchObject({
    date: 25 * MINUTE,
    countsDown: true,
    textStyle: "largeTitle",
    weight: "semibold",
    color: COLOURS.focus,
  });
  expect(all(rendered, "expanded", "DateText")[0]?.props).not.toHaveProperty("tabularDigits", false);
  expect(rendered.getByText("Pause").node.props).toMatchObject({ variant: "primary", color: COLOURS.focus });
  expect(ring(rendered)).toMatchObject({ value: 1, color: COLOURS.focus });
  await rendered.advanceTime(5 * MINUTE);
  expect(ring(rendered)?.value).toBeCloseTo(0.8);
  expect(() => rendered.getByText("Pause")).not.toThrow();
  await done(rendered);
});

test("expanded while paused: the time left stands still, Resume", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Start"));
  await rendered.advanceTime(10 * MINUTE);
  await rendered.press(rendered.getByText("Pause"));
  expect(panelTexts(rendered)).toContain("15:00");
  expect(() => rendered.getByText("paused")).not.toThrow();
  expect(ring(rendered)?.value).toBeCloseTo(0.6);
  expect(all(rendered, "expanded", "DateText")).toEqual([]);
  await rendered.advanceTime(5 * MINUTE);
  expect(panelTexts(rendered)).toContain("15:00");
  await rendered.press(rendered.getByText("Resume"));
  expect(all(rendered, "expanded", "DateText")[0]?.props).toMatchObject({ date: 30 * MINUTE });
  expect(() => rendered.getByText("Pause")).not.toThrow();
  await done(rendered);
});

test("expanded on a short break: green, one dot filled", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Skip"));
  expect(text(rendered, "Short break")).toMatchObject({ color: COLOURS.idle });
  expect(() => rendered.getByText("5 min")).not.toThrow();
  expect(rendered.getByText("Start").node.props).toMatchObject({ color: COLOURS.shortBreak });
  await rendered.press(rendered.getByText("Start"));
  expect(text(rendered, "Short break")).toMatchObject({ color: COLOURS.shortBreak });
  expect(ring(rendered)).toMatchObject({ color: COLOURS.shortBreak });
  expect(dots(rendered)).toEqual([1, 0, 0, 0]);
  expect(dotColours(rendered)).toEqual(Array(4).fill(COLOURS.shortBreak));
  expect(() => rendered.getByText("1 of 4 before the long break")).not.toThrow();
  await done(rendered);
});

test("expanded on a long break: blue, every dot filled", async () => {
  const rendered = await open(stored({ phase: "longBreak", cycle: 4, endsAt: 15 * MINUTE, remaining: 15 * MINUTE, length: 15 * MINUTE }));
  expect(text(rendered, "Long break")).toMatchObject({ color: COLOURS.longBreak });
  expect(ring(rendered)).toMatchObject({ color: COLOURS.longBreak });
  expect(dots(rendered)).toEqual([1, 1, 1, 1]);
  expect(() => rendered.getByText("4 of 4 done")).not.toThrow();
  await done(rendered);
});

test("Skip and Reset from a running session", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Start"));
  await rendered.press(rendered.getByText("Skip"));
  expect(() => rendered.getByText("Short break")).not.toThrow();
  expect(() => rendered.getByText("Start")).not.toThrow();
  await rendered.press(rendered.getByText("Reset"));
  expect(() => rendered.getByText("Ready to focus")).not.toThrow();
  expect(dots(rendered)).toEqual([0, 0, 0, 0]);
  await done(rendered);
});

test("a session that runs out moves the panel on by itself, to the done state", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Start"));
  await rendered.advanceTime(25 * MINUTE + RENDER_MS);
  expect(text(rendered, "Focus done · 1 of 4")).toMatchObject({ color: COLOURS.idle });
  expect(ring(rendered)).toMatchObject({ value: 1, color: COLOURS.idle });
  expect(dots(rendered)).toEqual([1, 0, 0, 0]);
  expect(rendered.getByText("Start break").node.props).toMatchObject({ variant: "primary", color: COLOURS.shortBreak });
  expect(rendered.getByText("Not now").node.props).toMatchObject({ variant: "plain" });
  expect(() => rendered.getByText("Skip")).toThrow();
  await done(rendered);
});

test("done: beside the notch a check in the next phase's colour, and Done", async () => {
  const timer = { phase: "longBreak", cycle: 4, endsAt: null, remaining: 15 * MINUTE, length: 15 * MINUTE };
  const rendered = await render(plugin, { storage: { [ID]: { timer, done: true } } });
  expect(compact(rendered).leading).toMatchObject({ name: "check-circle", color: COLOURS.longBreak });
  expect(compact(rendered).trailing).toMatchObject({ type: "Text", props: { value: "Done", weight: "medium", color: COLOURS.longBreak } });
  await rendered.expand();
  expect(() => rendered.getByText("Focus done · 4 of 4")).not.toThrow();
  expect(rendered.getByText("Start break").node.props).toMatchObject({ color: COLOURS.longBreak });
  await done(rendered);
});

test("done after a break: Start focus", async () => {
  const timer = { phase: "work", cycle: 1, endsAt: null, remaining: 25 * MINUTE, length: 25 * MINUTE };
  const rendered = await open({ storage: { [ID]: { timer, done: true } } });
  expect(() => rendered.getByText("Break done")).not.toThrow();
  expect(rendered.getByText("Start focus").node.props).toMatchObject({ variant: "primary", color: COLOURS.focus });
  await done(rendered);
});

test("the gear opens the settings, with a slider for each length; Done goes back", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByLabel("Settings"));
  expect(() => rendered.getByText("Start")).toThrow();
  const focus = rendered.getByLabel("Focus");
  expect(focus.node.props).toMatchObject({ value: 25, min: 5, max: 60, step: 1 });
  expect(rendered.getByLabel("Short break").node.props).toMatchObject({ value: 5, min: 1, max: 30 });
  expect(rendered.getByLabel("Long break").node.props).toMatchObject({ value: 15, min: 5, max: 45 });
  expect(() => rendered.getByText("25 min")).not.toThrow();
  await rendered.slide(focus, 40);
  expect(rendered.getByLabel("Focus").node.props).toMatchObject({ value: 40 });
  expect(() => rendered.getByText("40 min")).not.toThrow();
  await rendered.press(rendered.getByText("Done"));
  expect(() => rendered.getByText("Ready to focus")).not.toThrow();
  expect(() => rendered.getByText("Start")).not.toThrow();
  // The session not started yet takes the new length (NOT-158).
  expect(() => rendered.getByText("40 min")).not.toThrow();
  expect(panelTexts(rendered)).toContain("40:00");
  await done(rendered);
});

// The lengths (NOT-158): persisted, in ms, as `lengths`.
const lengths = (work: number, shortBreak: number, longBreak: number) => ({
  work: work * MINUTE,
  shortBreak: shortBreak * MINUTE,
  longBreak: longBreak * MINUTE,
});

async function settings(rendered: Rendered) {
  await rendered.press(rendered.getByLabel("Settings"));
  return {
    work: rendered.getByLabel("Focus").node.props.value,
    shortBreak: rendered.getByLabel("Short break").node.props.value,
    longBreak: rendered.getByLabel("Long break").node.props.value,
  };
}

test("each slider reaches its shortest and longest length", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByLabel("Settings"));
  for (const [label, min, max] of [
    ["Focus", 5, 60],
    ["Short break", 1, 30],
    ["Long break", 5, 45],
  ] as const) {
    await rendered.slide(rendered.getByLabel(label), min);
    expect(rendered.getByLabel(label).node.props).toMatchObject({ value: min });
    await rendered.slide(rendered.getByLabel(label), max);
    expect(rendered.getByLabel(label).node.props).toMatchObject({ value: max });
    expect(() => rendered.getByText(`${max} min`)).not.toThrow();
  }
  await rendered.slide(rendered.getByLabel("Focus"), 5);
  await rendered.press(rendered.getByText("Done"));
  expect(panelTexts(rendered)).toContain("05:00");
  await done(rendered);
});

test("stored lengths survive a restart: the sliders and the session use them", async () => {
  const rendered = await open({ storage: { [ID]: { lengths: lengths(40, 10, 30) } } });
  expect(() => rendered.getByText("40 min")).not.toThrow();
  expect(panelTexts(rendered)).toContain("40:00");
  await rendered.press(rendered.getByText("Skip"));
  expect(() => rendered.getByText("10 min")).not.toThrow();
  expect(await settings(rendered)).toEqual({ work: 40, shortBreak: 10, longBreak: 30 });
  await done(rendered);
});

test("a stored length out of its range, or not a length, takes its default", async () => {
  const stored = { work: 61 * MINUTE, shortBreak: "5", longBreak: 20 * MINUTE };
  const rendered = await open({ storage: { [ID]: { lengths: stored } } });
  expect(await settings(rendered)).toEqual({ work: 25, shortBreak: 5, longBreak: 20 });
  await done(rendered);
  const garbage = await open({ storage: { [ID]: { lengths: "garbage" } } });
  expect(await settings(garbage)).toEqual({ work: 25, shortBreak: 5, longBreak: 15 });
  await done(garbage);
});

test("a new length during a running session waits for the next one", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Start"));
  await rendered.press(rendered.getByLabel("Settings"));
  await rendered.slide(rendered.getByLabel("Focus"), 40);
  await rendered.slide(rendered.getByLabel("Short break"), 10);
  await rendered.press(rendered.getByText("Done"));
  expect(all(rendered, "expanded", "DateText")[0]?.props).toMatchObject({ date: 25 * MINUTE });
  expect(ring(rendered)?.value).toBe(1);
  await rendered.advanceTime(25 * MINUTE + RENDER_MS);
  expect(() => rendered.getByText("10 min")).not.toThrow();
  await rendered.press(rendered.getByText("Start break"));
  await rendered.press(rendered.getByText("Skip"));
  expect(() => rendered.getByText("40 min")).not.toThrow();
  await done(rendered);
});

test("a new length during a paused session waits for the next one", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Start"));
  await rendered.advanceTime(10 * MINUTE);
  await rendered.press(rendered.getByText("Pause"));
  await rendered.press(rendered.getByLabel("Settings"));
  await rendered.slide(rendered.getByLabel("Focus"), 5);
  await rendered.press(rendered.getByText("Done"));
  expect(panelTexts(rendered)).toContain("15:00");
  expect(() => rendered.getByText("paused")).not.toThrow();
  expect(ring(rendered)?.value).toBeCloseTo(0.6);
  await rendered.press(rendered.getByText("Reset"));
  expect(() => rendered.getByText("5 min")).not.toThrow();
  await done(rendered);
});
