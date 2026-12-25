import { describe, expect, it } from "vitest";
import {
  DEFAULT_LENGTHS,
  initial,
  type Lengths,
  LONG_BREAK_EVERY,
  pause,
  reset,
  restore,
  retime,
  skip,
  start,
  status,
  type Timer,
  tick,
} from "../src/timer.ts";

const MINUTE = 60_000;
const T0 = 1_000_000;
const L = DEFAULT_LENGTHS;
/** Lengths other than the defaults: 40, 10 and 30 minutes. */
const OTHER: Lengths = { work: 40 * MINUTE, shortBreak: 10 * MINUTE, longBreak: 30 * MINUTE };
const shortBreak = (cycle: number, length = 5 * MINUTE): Timer => ({ phase: "shortBreak", cycle, endsAt: null, remaining: length, length });

/** The phase `timer` is on, started at `now` and run to its end. */
function finishWork(timer: Timer, now = T0, lengths = L): Timer {
  const running = start(timer, now);
  return tick(running, (running.endsAt as number) + 1, lengths);
}

describe("the Focus timer model", () => {
  it("starts idle on a work session of 25 minutes, with no cycle done", () => {
    expect(initial).toEqual({ phase: "work", cycle: 0, endsAt: null, remaining: 25 * MINUTE, length: 25 * MINUTE });
    expect(status(initial)).toBe("idle");
    expect(DEFAULT_LENGTHS).toEqual({ work: 25 * MINUTE, shortBreak: 5 * MINUTE, longBreak: 15 * MINUTE });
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
    expect(tick(running, T0 + 25 * MINUTE - 1, L)).toBe(running);
    expect(tick(running, T0 + 25 * MINUTE, L)).toEqual(shortBreak(1));
  });

  it("tick while stopped changes nothing", () => {
    expect(tick(initial, T0 + 99 * MINUTE, L)).toBe(initial);
  });

  it("finishes a phase late as at its end: asleep across the end, it completes on wake, once", () => {
    const woke = tick(start(initial, T0), T0 + 3 * 60 * MINUTE, L);
    expect(woke).toEqual(shortBreak(1));
    expect(status(woke)).toBe("idle");
  });

  it("pause keeps the time left; resume runs it from then", () => {
    const paused = pause(start(initial, T0), T0 + 10 * MINUTE, L);
    expect(paused).toEqual({ ...initial, remaining: 15 * MINUTE });
    expect(status(paused)).toBe("paused");
    const resumed = start(paused, T0 + 60 * MINUTE);
    expect(resumed.endsAt).toBe(T0 + 75 * MINUTE);
    expect(tick(resumed, T0 + 75 * MINUTE, L).phase).toBe("shortBreak");
  });

  it("pause with less than a second left keeps those milliseconds", () => {
    const paused = pause(start(initial, T0), T0 + 25 * MINUTE - 400, L);
    expect(paused.remaining).toBe(400);
    expect(status(paused)).toBe("paused");
    const resumed = start(paused, T0 + 30 * MINUTE);
    expect(tick(resumed, T0 + 30 * MINUTE + 399, L)).toBe(resumed);
    expect(tick(resumed, T0 + 30 * MINUTE + 400, L).phase).toBe("shortBreak");
  });

  it("pause at or after the end finishes the phase instead", () => {
    const running = start(initial, T0);
    expect(pause(running, T0 + 25 * MINUTE, L)).toEqual(shortBreak(1));
    expect(pause(running, T0 + 26 * MINUTE, OTHER)).toEqual(shortBreak(1, 10 * MINUTE));
  });

  it("pause while stopped changes nothing", () => {
    expect(pause(initial, T0, L)).toBe(initial);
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
    expect(skip(start(initial, T0), L)).toEqual(shortBreak(1));
    expect(skip(initial, L)).toEqual(shortBreak(1));
  });

  it("skip during a break goes to the next work session, idle", () => {
    expect(skip(start(skip(initial, L), T0), L)).toEqual({
      phase: "work",
      cycle: 1,
      endsAt: null,
      remaining: 25 * MINUTE,
      length: 25 * MINUTE,
    });
    const longBreak = { phase: "longBreak", cycle: 4, endsAt: T0, remaining: 15 * MINUTE, length: 15 * MINUTE } as const;
    expect(skip(longBreak, L)).toEqual(initial);
  });

  it("reset goes back to the first work session, idle, from any state", () => {
    expect(reset(L)).toEqual(initial);
  });

  it("an idle phase of a break is idle, and a paused one is paused", () => {
    expect(status(skip(initial, L))).toBe("idle");
    expect(status(pause(start(skip(initial, L), T0), T0 + 1, L))).toBe("paused");
  });
});

describe("the lengths (NOT-158)", () => {
  it("each next phase, and a reset, takes the length given", () => {
    expect(skip(initial, OTHER)).toEqual(shortBreak(1, 10 * MINUTE));
    const work = skip(start(shortBreak(1), T0), OTHER);
    expect(work).toEqual({ phase: "work", cycle: 1, endsAt: null, remaining: 40 * MINUTE, length: 40 * MINUTE });
    expect(skip({ ...shortBreak(3), cycle: 3, phase: "work" }, OTHER)).toMatchObject({ phase: "longBreak", length: 30 * MINUTE });
    expect(skip({ phase: "longBreak", cycle: 4, endsAt: null, remaining: 1, length: 1 }, OTHER)).toEqual(reset(OTHER));
    expect(reset(OTHER)).toEqual({ phase: "work", cycle: 0, endsAt: null, remaining: 40 * MINUTE, length: 40 * MINUTE });
  });

  it("a phase keeps the length it started with: paused or running, a new length waits for the next phase", () => {
    const running = start(initial, T0);
    expect(retime(running, OTHER)).toBe(running);
    const paused = pause(running, T0 + 10 * MINUTE, L);
    expect(retime(paused, OTHER)).toBe(paused);
    expect(status(paused)).toBe("paused");
    // Paused with more left than the new length: still paused, as its own length says.
    expect(status(retime(paused, { ...L, work: 5 * MINUTE }))).toBe("paused");
  });

  it("an idle phase hasn't started, so it takes a new length at once", () => {
    expect(retime(initial, OTHER)).toEqual(reset(OTHER));
    expect(retime(shortBreak(2), OTHER)).toEqual(shortBreak(2, 10 * MINUTE));
    expect(retime(initial, L)).toBe(initial);
  });
});

describe("restoring a stored timer", () => {
  const valid: Timer = { phase: "shortBreak", cycle: 2, endsAt: T0, remaining: 5 * MINUTE, length: 5 * MINUTE };

  it("keeps a valid one, of any length", () => {
    expect(restore(valid, L)).toBe(valid);
    expect(restore(initial, L)).toBe(initial);
    const short = { phase: "longBreak", cycle: 4, endsAt: null, remaining: 1, length: 1 };
    expect(restore(short, L)).toBe(short);
    const long = { ...valid, remaining: 60 * MINUTE, length: 60 * MINUTE };
    expect(restore(long, L)).toBe(long);
    expect(restore({ ...valid, endsAt: -5 }, L)).toEqual({ ...valid, endsAt: -5 });
  });

  it.each([
    ["nothing", undefined],
    ["null", null],
    ["a number", 3],
    ["an unknown phase", { ...valid, phase: "nap" }],
    ["an inherited phase name", { ...valid, phase: "toString" }],
    ["a phase that isn't a string", { ...valid, phase: 1 }],
    ["a phase left out", { cycle: 0, endsAt: null, remaining: 1, length: 1 }],
    ["a fractional cycle", { ...valid, cycle: 1.5 }],
    ["a negative cycle", { ...valid, cycle: -1 }],
    ["a cycle past a long break", { ...valid, cycle: LONG_BREAK_EVERY + 1 }],
    ["a cycle that isn't a number", { ...valid, cycle: "1" }],
    ["an end that isn't a number", { ...valid, endsAt: "soon" }],
    ["an infinite end", { ...valid, endsAt: Number.POSITIVE_INFINITY }],
    ["an end left out", { phase: "work", cycle: 0, remaining: 1, length: 1 }],
    ["no time left", { ...valid, remaining: 0 }],
    ["more time left than the phase has", { ...valid, remaining: 5 * MINUTE + 1 }],
    ["time left that isn't a number", { ...valid, remaining: "1" }],
    ["time left that isn't finite", { ...valid, remaining: Number.NaN }],
    ["a length left out (an earlier version's)", { phase: "work", cycle: 0, endsAt: null, remaining: 1 }],
    ["a length that isn't a number", { ...valid, length: "5" }],
    ["an infinite length", { ...valid, remaining: 1, length: Number.POSITIVE_INFINITY }],
  ])("starts again from the first work session, at the lengths given, for %s", (_, value) => {
    expect(restore(value, L)).toEqual(initial);
    expect(restore(value, OTHER)).toEqual(reset(OTHER));
  });
});
