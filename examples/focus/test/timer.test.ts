import { describe, expect, it } from "vitest";
import { DURATIONS, initial, LONG_BREAK_EVERY, pause, reset, restore, skip, start, status, type Timer, tick } from "../src/timer.ts";

const MINUTE = 60_000;
const T0 = 1_000_000;

/** The phase `timer` is on, started at `now` and run to its end. */
function finishWork(timer: Timer, now = T0): Timer {
  const running = start(timer, now);
  return tick(running, (running.endsAt as number) + 1);
}

describe("the Focus timer model", () => {
  it("starts idle on a work session of 25 minutes, with no cycle done", () => {
    expect(initial).toEqual({ phase: "work", cycle: 0, endsAt: null, remaining: 25 * MINUTE });
    expect(status(initial)).toBe("idle");
    expect(DURATIONS).toEqual({ work: 25 * MINUTE, shortBreak: 5 * MINUTE, longBreak: 15 * MINUTE });
    expect(LONG_BREAK_EVERY).toBe(4);
  });

  it("start sets the end from the time left, and runs", () => {
    const running = start(initial, T0);
    expect(running).toEqual({ ...initial, endsAt: T0 + 25 * MINUTE });
    expect(status(running)).toBe("running");
  });

  it("start while running changes nothing", () => {
    const running = start(initial, T0);
    expect(start(running, T0 + MINUTE)).toBe(running);
  });

  it("tick before the end changes nothing, at the end finishes the phase", () => {
    const running = start(initial, T0);
    expect(tick(running, T0 + 25 * MINUTE - 1)).toBe(running);
    expect(tick(running, T0 + 25 * MINUTE)).toEqual({ phase: "shortBreak", cycle: 1, endsAt: null, remaining: 5 * MINUTE });
  });

  it("tick while stopped changes nothing", () => {
    expect(tick(initial, T0 + 99 * MINUTE)).toBe(initial);
  });

  it("finishes a phase late as at its end: asleep across the end, it completes on wake, once", () => {
    const woke = tick(start(initial, T0), T0 + 3 * 60 * MINUTE);
    expect(woke).toEqual({ phase: "shortBreak", cycle: 1, endsAt: null, remaining: 5 * MINUTE });
    expect(status(woke)).toBe("idle");
  });

  it("pause keeps the time left; resume runs it from then", () => {
    const paused = pause(start(initial, T0), T0 + 10 * MINUTE);
    expect(paused).toEqual({ ...initial, remaining: 15 * MINUTE });
    expect(status(paused)).toBe("paused");
    const resumed = start(paused, T0 + 60 * MINUTE);
    expect(resumed.endsAt).toBe(T0 + 75 * MINUTE);
    expect(tick(resumed, T0 + 75 * MINUTE).phase).toBe("shortBreak");
  });

  it("pause with less than a second left keeps those milliseconds", () => {
    const paused = pause(start(initial, T0), T0 + 25 * MINUTE - 400);
    expect(paused.remaining).toBe(400);
    expect(status(paused)).toBe("paused");
    const resumed = start(paused, T0 + 30 * MINUTE);
    expect(tick(resumed, T0 + 30 * MINUTE + 399)).toBe(resumed);
    expect(tick(resumed, T0 + 30 * MINUTE + 400).phase).toBe("shortBreak");
  });

  it("pause at or after the end finishes the phase instead", () => {
    const running = start(initial, T0);
    const done = { phase: "shortBreak", cycle: 1, endsAt: null, remaining: 5 * MINUTE };
    expect(pause(running, T0 + 25 * MINUTE)).toEqual(done);
    expect(pause(running, T0 + 26 * MINUTE)).toEqual(done);
  });

  it("pause while stopped changes nothing", () => {
    expect(pause(initial, T0)).toBe(initial);
  });

  it("a long break comes every 4 work sessions, then the count starts again", () => {
    let timer = initial;
    const phases: string[] = [];
    for (let i = 0; i < 10; i++) {
      timer = finishWork(timer);
      phases.push(`${timer.phase}:${timer.cycle}`);
    }
    expect(phases).toEqual([
      "shortBreak:1",
      "work:1",
      "shortBreak:2",
      "work:2",
      "shortBreak:3",
      "work:3",
      "longBreak:4",
      "work:0",
      "shortBreak:1",
      "work:1",
    ]);
  });

  it("skip during work ends it as if it had run out, counting the cycle", () => {
    expect(skip(start(initial, T0))).toEqual({ phase: "shortBreak", cycle: 1, endsAt: null, remaining: 5 * MINUTE });
    expect(skip(initial)).toEqual({ phase: "shortBreak", cycle: 1, endsAt: null, remaining: 5 * MINUTE });
  });

  it("skip during a break goes to the next work session, idle", () => {
    const shortBreak = start(skip(initial), T0);
    expect(skip(shortBreak)).toEqual({ phase: "work", cycle: 1, endsAt: null, remaining: 25 * MINUTE });
    const longBreak = { phase: "longBreak", cycle: 4, endsAt: T0, remaining: 15 * MINUTE } as const;
    expect(skip(longBreak)).toEqual(initial);
  });

  it("reset goes back to the first work session, idle, from any state", () => {
    expect(reset()).toBe(initial);
  });

  it("an idle phase of a break is idle, and a paused one is paused", () => {
    expect(status(skip(initial))).toBe("idle");
    expect(status(pause(start(skip(initial), T0), T0 + 1))).toBe("paused");
  });
});

describe("restoring a stored timer", () => {
  const valid: Timer = { phase: "shortBreak", cycle: 2, endsAt: T0, remaining: 5 * MINUTE };

  it("keeps a valid one", () => {
    expect(restore(valid)).toBe(valid);
    expect(restore(initial)).toBe(initial);
    expect(restore({ phase: "longBreak", cycle: 4, endsAt: null, remaining: 1 })).toEqual({
      phase: "longBreak",
      cycle: 4,
      endsAt: null,
      remaining: 1,
    });
    expect(restore({ ...valid, endsAt: -5 })).toEqual({ ...valid, endsAt: -5 });
  });

  it.each([
    ["nothing", undefined],
    ["null", null],
    ["a number", 3],
    ["an unknown phase", { ...valid, phase: "nap" }],
    ["an inherited phase name", { ...valid, phase: "toString" }],
    ["a phase that isn't a string", { ...valid, phase: 1 }],
    ["a phase left out", { cycle: 0, endsAt: null, remaining: 1 }],
    ["a fractional cycle", { ...valid, cycle: 1.5 }],
    ["a negative cycle", { ...valid, cycle: -1 }],
    ["a cycle past a long break", { ...valid, cycle: LONG_BREAK_EVERY + 1 }],
    ["a cycle that isn't a number", { ...valid, cycle: "1" }],
    ["an end that isn't a number", { ...valid, endsAt: "soon" }],
    ["an infinite end", { ...valid, endsAt: Number.POSITIVE_INFINITY }],
    ["an end left out", { phase: "work", cycle: 0, remaining: 1 }],
    ["no time left", { ...valid, remaining: 0 }],
    ["more time left than the phase has", { ...valid, remaining: 5 * MINUTE + 1 }],
    ["time left that isn't a number", { ...valid, remaining: "1" }],
    ["time left that isn't finite", { ...valid, remaining: Number.NaN }],
  ])("starts again from the first work session for %s", (_, value) => {
    expect(restore(value)).toBe(initial);
  });
});
