import { expect, test } from "bun:test";
import { fileURLToPath } from "node:url";
import { type Rendered, render } from "@notcho/test";

// The plugin's folder, found from this file, so the tests run from any working directory.
const plugin = fileURLToPath(new URL("..", import.meta.url));
const ID = "dev.notcho.examples.focus";
const MINUTE = 60_000;
// A render the session's checks set off comes in a 0 ms timer deep in their chain, so 4 ms later (the clamp, §13.2).
const RENDER_MS = 4;

/** The phase the panel names, and the end its countdown shows (null when stopped). */
function shown(rendered: Rendered) {
  const tree = JSON.stringify(rendered.getTree("expanded"));
  // A work session's title is "Ready to focus" until it starts, then "Focus" (views.test.tsx checks which).
  const title = ["Ready to focus", "Focus", "Short break", "Long break"].find((label) => tree.includes(`"${label}"`));
  const phase = title === "Ready to focus" || title === "Focus" ? "Work" : title;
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
  expect(() => rendered.getByText("Start")).not.toThrow();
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

test("the wall clock moving forward past the end finishes the session within a second", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Start"));
  await rendered.advanceTime(10 * MINUTE);
  await rendered.setClock(new Date(60 * MINUTE));
  expect(shown(rendered).phase).toBe("Work");
  await rendered.advanceTime(1000 + RENDER_MS);
  expect(shown(rendered).phase).toBe("Short break");
  await done(rendered);
});

test("the wall clock moving back keeps the end the countdown shows", async () => {
  const rendered = await open();
  await rendered.press(rendered.getByText("Start"));
  await rendered.advanceTime(10 * MINUTE);
  await rendered.setClock(new Date(0));
  await rendered.advanceTime(15 * MINUTE);
  expect(shown(rendered)).toEqual({ phase: "Work", endsAt: 25 * MINUTE });
  await rendered.advanceTime(10 * MINUTE + RENDER_MS);
  expect(shown(rendered).phase).toBe("Short break");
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
    await rendered.press(rendered.getByText("Start"));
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
  const stored = { phase: "work", cycle: 0, endsAt: 10 * MINUTE, remaining: 25 * MINUTE };
  const rendered = await open({ storage: { [ID]: { timer: stored } } });
  expect(shown(rendered)).toEqual({ phase: "Work", endsAt: 10 * MINUTE });
  expect(() => rendered.getByText("Pause")).not.toThrow();
  await rendered.advanceTime(10 * MINUTE + RENDER_MS);
  expect(shown(rendered).phase).toBe("Short break");
  await done(rendered);
});

test("a stored session whose end passed while unloaded completes on load", async () => {
  const stored = { phase: "work", cycle: 3, endsAt: 0, remaining: 25 * MINUTE };
  const rendered = await open({ storage: { [ID]: { timer: stored } }, clock: new Date(5 * MINUTE) });
  expect(shown(rendered)).toEqual({ phase: "Long break", endsAt: null });
  await done(rendered);
});

test("a stored value that isn't a timer starts over", async () => {
  const rendered = await open({ storage: { [ID]: { timer: "garbage" } } });
  expect(shown(rendered)).toEqual({ phase: "Work", endsAt: null });
  await done(rendered);
});
