import { expect, setDefaultTimeout, test } from "bun:test";
import { fileURLToPath } from "node:url";
import { type Rendered, render } from "@notcho/test";

// The plugin's folder, found from this file, so the tests run from any working directory.
const plugin = fileURLToPath(new URL("..", import.meta.url));
const ID = "dev.notcho.examples.focus";
const MINUTE = 60_000;
// A render the session's checks set off comes in a 0 ms timer deep in their chain, so 4 ms later (the clamp, §13.2).
const RENDER_MS = 4;
// Sessions run for simulated minutes with the panel open, which redraws its ring every second: over
// 5 s on a loaded machine.
setDefaultTimeout(20_000);

/** The phase the panel names, and the end its countdown shows (null when stopped). */
function shown(rendered: Rendered) {
  const tree = JSON.stringify(rendered.getTree("expanded"));
  // A work session's title is "Ready to focus" until it starts, then "Focus" (views.test.tsx checks which).
  const title = ["Ready to focus", "Focus", "Short break", "Long break"].find((label) => tree.includes(`"${label}"`));
  // Once a phase runs out, the title names it: the phase waiting is the one after (the fourth work session's, a long break).
  const ranOut = /"Focus done · (\d) of 4"/.exec(tree)?.[1];
  const after = ranOut === undefined ? undefined : ranOut === "4" ? "Long break" : "Short break";
  const phase = after ?? (tree.includes('"Break done"') || title === "Ready to focus" || title === "Focus" ? "Work" : title);
  const end = /"date":(-?\d+)/.exec(tree)?.[1];
  return { phase, endsAt: end === undefined ? null : Number(end) };
}

async function open(options: Parameters<typeof render>[1] = {}) {
  const rendered = await render(plugin, options);
  await rendered.expand();
  return rendered;
}

async function done(rendered: Rendered) {
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
}

test("a work session runs 25 minutes, then waits on a short break", async () => {
  const rendered = await open();
  expect(shown(rendered)).toEqual({ phase: "Work", endsAt: null });
  await rendered.press(rendered.getByText("Start"));
  expect(shown(rendered)).toEqual({ phase: "Work", endsAt: 25 * MINUTE });
  await rendered.advanceTime(25 * MINUTE - 1);
  expect(shown(rendered).phase).toBe("Work");
  await rendered.advanceTime(1 + RENDER_MS);
  expect(shown(rendered)).toEqual({ phase: "Short break", endsAt: null });
  expect(() => rendered.getByText("Start break")).not.toThrow();
  await done(rendered);
});

test("pause keeps the time left, to the millisecond, and resume runs it", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Start"));
  await rendered.advanceTime(25 * MINUTE - 400);
  await rendered.press(rendered.getByText("Pause"));
  expect(shown(rendered)).toEqual({ phase: "Work", endsAt: null });
  await rendered.advanceTime(10 * MINUTE);
  expect(shown(rendered).phase).toBe("Work");
  await rendered.press(rendered.getByText("Resume"));
  expect(shown(rendered).endsAt).toBe(35 * MINUTE);
  await rendered.advanceTime(399);
  expect(shown(rendered).phase).toBe("Work");
  await rendered.advanceTime(1 + RENDER_MS);
  expect(shown(rendered).phase).toBe("Short break");
  await done(rendered);
});

test("a session asleep across its end completes on wake", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Start"));
  await rendered.advanceTime(10 * MINUTE);
  await rendered.sleep();
  await rendered.advanceTime(60 * MINUTE);
  await rendered.wake();
  await rendered.expand();
  // The ring's once-a-second render fires on wake too, so the session's frame comes a render later.
  await rendered.advanceTime(RENDER_MS);
  expect(shown(rendered)).toEqual({ phase: "Short break", endsAt: null });
  await done(rendered);
});

test("the wall clock moving forward past the end moves the end with it: the session keeps its length", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Start"));
  await rendered.advanceTime(10 * MINUTE);
  await rendered.setClock(new Date(60 * MINUTE));
  await rendered.advanceTime(1000 + RENDER_MS);
  expect(shown(rendered)).toEqual({ phase: "Work", endsAt: 75 * MINUTE });
  await rendered.advanceTime(14 * MINUTE);
  expect(shown(rendered).phase).toBe("Work");
  await rendered.advanceTime(MINUTE + RENDER_MS);
  expect(shown(rendered).phase).toBe("Short break");
  await done(rendered);
});

test("the wall clock moving back moves the end with it: the session doesn't run long", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Start"));
  await rendered.advanceTime(10 * MINUTE);
  await rendered.setClock(new Date(0));
  await rendered.advanceTime(1000 + RENDER_MS);
  expect(shown(rendered)).toEqual({ phase: "Work", endsAt: 15 * MINUTE });
  await rendered.advanceTime(14 * MINUTE);
  expect(shown(rendered).phase).toBe("Work");
  await rendered.advanceTime(MINUTE + RENDER_MS);
  expect(shown(rendered).phase).toBe("Short break");
  await done(rendered);
});

test("a wall-clock change while paused changes nothing", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Start"));
  await rendered.advanceTime(10 * MINUTE);
  await rendered.press(rendered.getByText("Pause"));
  await rendered.setClock(new Date(3 * 60 * MINUTE));
  await rendered.advanceTime(MINUTE);
  await rendered.press(rendered.getByText("Resume"));
  expect(shown(rendered)).toEqual({ phase: "Work", endsAt: 3 * 60 * MINUTE + MINUTE + 15 * MINUTE });
  await done(rendered);
});

test("skip during a break goes to the next work session; reset starts over", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Skip"));
  expect(shown(rendered).phase).toBe("Short break");
  await rendered.press(rendered.getByText("Start"));
  await rendered.press(rendered.getByText("Skip"));
  expect(shown(rendered)).toEqual({ phase: "Work", endsAt: null });
  await rendered.press(rendered.getByText("Reset"));
  expect(shown(rendered)).toEqual({ phase: "Work", endsAt: null });
  await done(rendered);
});

test("every fourth break is a long one", async () => {
  const rendered = await open();
  const phases: (string | undefined)[] = [];
  let now = 0;
  for (let i = 0; i < 8; i++) {
    // "Start", then "Start break" or "Start focus" once a phase has run out.
    await rendered.press(rendered.getByText(/^Start/));
    const end = shown(rendered).endsAt ?? now;
    // Closed, as the notch mostly is while a session runs, so the panel's ring doesn't render each second. The core
    // sends the panel's frames only while it is open, so it is opened again to read the next phase.
    await rendered.collapse();
    await rendered.advanceTime(end - now);
    await rendered.expand();
    await rendered.advanceTime(RENDER_MS);
    now = end + RENDER_MS;
    phases.push(shown(rendered).phase);
  }
  expect(phases).toEqual(["Short break", "Work", "Short break", "Work", "Short break", "Work", "Long break", "Work"]);
  await done(rendered);
});

test("a stored running session resumes on load, and completes at its end", async () => {
  const stored = { phase: "work", cycle: 0, endsAt: 10 * MINUTE, remaining: 25 * MINUTE, length: 25 * MINUTE };
  const rendered = await open({ storage: { [ID]: { timer: stored } } });
  expect(shown(rendered)).toEqual({ phase: "Work", endsAt: 10 * MINUTE });
  expect(() => rendered.getByText("Pause")).not.toThrow();
  await rendered.advanceTime(10 * MINUTE + RENDER_MS);
  expect(shown(rendered).phase).toBe("Short break");
  await done(rendered);
});

test("a stored session whose end passed while unloaded completes on load", async () => {
  const stored = { phase: "work", cycle: 3, endsAt: 0, remaining: 25 * MINUTE, length: 25 * MINUTE };
  const rendered = await open({ storage: { [ID]: { timer: stored } }, clock: new Date(5 * MINUTE) });
  expect(shown(rendered)).toEqual({ phase: "Long break", endsAt: null });
  await done(rendered);
});

test("a stored value that isn't a timer starts over", async () => {
  const rendered = await open({ storage: { [ID]: { timer: "garbage" } } });
  expect(shown(rendered)).toEqual({ phase: "Work", endsAt: null });
  await done(rendered);
});

// The alert when a phase runs out (NOT-157, §9.4): the panel opens on its own, unless the core holds it back.
const ALERT = { plugin: ID, duration: 8000 };
// Time for the panel to open, or close, past its animation.
const SETTLE_MS = 2000;

/**
 * Opened with the hotkey, so the pointer never enters: the core holds an alert back while the pointer is over the
 * notch, and `collapse()` is a click outside that doesn't move the pointer away.
 */
async function openByHotkey(options: Parameters<typeof render>[1] = {}) {
  const rendered = await render(plugin, options);
  await rendered.pressHotkey();
  return rendered;
}

/** Starts a work session with the panel closed, and runs it out: the alert asks to open the panel. */
async function runOut() {
  const rendered = await openByHotkey();
  await rendered.press(rendered.getByText("Start"));
  await rendered.collapse();
  await rendered.advanceTime(25 * MINUTE + RENDER_MS);
  expect(rendered.alerts).toEqual([ALERT]);
  await rendered.advanceTime(SETTLE_MS);
  return rendered;
}

test("a session that runs out alerts: the panel opens on it, and its action starts the break", async () => {
  const rendered = await runOut();
  expect(rendered.state).toBe("expanded");
  expect(() => rendered.getByText("Focus done · 1 of 4")).not.toThrow();
  await rendered.press(rendered.getByText("Start break"));
  expect(shown(rendered).phase).toBe("Short break");
  expect(shown(rendered).endsAt).not.toBeNull();
  expect(() => rendered.getByText("Pause")).not.toThrow();
  await done(rendered);
});

test("a break that runs out offers the next work session", async () => {
  const rendered = await render(plugin, {
    storage: { [ID]: { timer: { phase: "shortBreak", cycle: 1, endsAt: 5 * MINUTE, remaining: 5 * MINUTE, length: 5 * MINUTE } } },
  });
  await rendered.advanceTime(5 * MINUTE + RENDER_MS + SETTLE_MS);
  expect(rendered.alerts).toEqual([ALERT]);
  expect(rendered.state).toBe("expanded");
  expect(() => rendered.getByText("Break done")).not.toThrow();
  await rendered.press(rendered.getByText("Start focus"));
  expect(shown(rendered)).toMatchObject({ phase: "Work" });
  expect(shown(rendered).endsAt).not.toBeNull();
  await done(rendered);
});

test("Not now closes the alert and leaves the next phase waiting", async () => {
  const rendered = await runOut();
  await rendered.press(rendered.getByText("Not now"));
  await rendered.advanceTime(SETTLE_MS);
  expect(rendered.state).toBe("idle");
  await rendered.pressHotkey();
  expect(shown(rendered)).toEqual({ phase: "Short break", endsAt: null });
  expect(() => rendered.getByText("Start")).not.toThrow();
  await done(rendered);
});

test("skip and reset don't alert", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Start"));
  await rendered.press(rendered.getByText("Skip"));
  await rendered.press(rendered.getByText("Start"));
  await rendered.press(rendered.getByText("Reset"));
  await rendered.advanceTime(60 * MINUTE);
  expect(rendered.alerts).toEqual([]);
  await done(rendered);
});

test("with the panel open, the alert waits, and shows once the panel closes", async () => {
  const rendered = await openByHotkey();
  await rendered.press(rendered.getByText("Start"));
  await rendered.advanceTime(25 * MINUTE + RENDER_MS);
  expect(rendered.alerts).toEqual([ALERT]);
  expect(() => rendered.getByText("Focus done · 1 of 4")).not.toThrow();
  await rendered.collapse();
  await rendered.advanceTime(SETTLE_MS);
  expect(rendered.state).toBe("expanded");
  expect(() => rendered.getByText("Start break")).not.toThrow();
  await done(rendered);
});

/** The compact slots: the leading icon and the trailing text. */
const compactDone = (rendered: Rendered) => ({
  leading: rendered.getTree("compactLeading")?.props.name,
  trailing: rendered.getTree("compactTrailing")?.props.value,
});

test("an alert the core refuses (not granted) leaves the done state beside the notch", async () => {
  const rendered = await openByHotkey({ permissions: { [ID]: ["storage"] } });
  await rendered.press(rendered.getByText("Start"));
  await rendered.collapse();
  await rendered.advanceTime(25 * MINUTE + RENDER_MS);
  await rendered.advanceTime(SETTLE_MS);
  expect(rendered.state).toBe("idle");
  expect(compactDone(rendered)).toEqual({ leading: "check-circle", trailing: "Done" });
  await done(rendered);
});

test("an alert left waiting past its 60 s expires: the done state stays beside the notch", async () => {
  const rendered = await openByHotkey();
  await rendered.press(rendered.getByText("Start"));
  await rendered.advanceTime(25 * MINUTE + RENDER_MS);
  expect(rendered.alerts).toEqual([ALERT]);
  await rendered.advanceTime(61_000);
  await rendered.collapse();
  await rendered.advanceTime(SETTLE_MS);
  expect(rendered.state).toBe("idle");
  expect(compactDone(rendered)).toEqual({ leading: "check-circle", trailing: "Done" });
  await rendered.advanceTime(10 * MINUTE);
  expect(compactDone(rendered)).toEqual({ leading: "check-circle", trailing: "Done" });
  await done(rendered);
});

test("the done state survives a restart", async () => {
  const timer = { phase: "shortBreak", cycle: 1, endsAt: null, remaining: 5 * MINUTE, length: 5 * MINUTE };
  const rendered = await render(plugin, { storage: { [ID]: { timer, done: true } } });
  expect(compactDone(rendered)).toEqual({ leading: "check-circle", trailing: "Done" });
  await rendered.expand();
  expect(() => rendered.getByText("Focus done · 1 of 4")).not.toThrow();
  await done(rendered);
});
