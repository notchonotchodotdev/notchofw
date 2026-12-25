import { describe, expect, it } from "vitest";
import { countdown, doneTitle, fractionLeft, left } from "../src/display.ts";
import { initial, type Timer } from "../src/timer.ts";

const MINUTE = 60_000;
const running: Timer = { phase: "work", cycle: 0, endsAt: 25 * MINUTE, remaining: 25 * MINUTE, length: 25 * MINUTE };

describe("what the Focus views show", () => {
  it("counts the time left from the end while running, else from what is kept", () => {
    expect(left(initial, 123)).toBe(25 * MINUTE);
    expect(left({ ...initial, remaining: 7 }, 123)).toBe(7);
    expect(left(running, 5 * MINUTE)).toBe(20 * MINUTE);
    expect(left(running, 25 * MINUTE)).toBe(0);
  });

  it("never counts below zero past the end", () => {
    expect(left(running, 25 * MINUTE + 1)).toBe(0);
  });

  it("gives the fraction of the phase left, held within 0–1", () => {
    expect(fractionLeft(initial, 0)).toBe(1);
    expect(fractionLeft(running, 5 * MINUTE)).toBe(0.8);
    expect(fractionLeft({ phase: "shortBreak", cycle: 1, endsAt: null, remaining: MINUTE, length: 5 * MINUTE }, 0)).toBe(0.2);
    // Of the phase's own length, not the one set since.
    expect(fractionLeft({ phase: "work", cycle: 1, endsAt: null, remaining: 10 * MINUTE, length: 40 * MINUTE }, 0)).toBe(0.25);
    expect(fractionLeft(running, 30 * MINUTE)).toBe(0);
    // A wall clock moved back puts the end further away than the phase is long.
    expect(fractionLeft(running, -MINUTE)).toBe(1);
  });

  it("shows mm:ss, rounding a part second up", () => {
    expect(countdown(25 * MINUTE)).toBe("25:00");
    expect(countdown(5 * MINUTE + 9_000)).toBe("05:09");
    expect(countdown(59_001)).toBe("01:00");
    expect(countdown(1)).toBe("00:01");
    expect(countdown(0)).toBe("00:00");
    expect(countdown(60 * MINUTE)).toBe("60:00");
  });

  it("names a phase that ran out from the one after it: a work session with its count, else a break", () => {
    expect(doneTitle({ phase: "shortBreak", cycle: 1, endsAt: null, remaining: 5 * MINUTE, length: 5 * MINUTE })).toBe(
      "Focus done · 1 of 4",
    );
    expect(doneTitle({ phase: "longBreak", cycle: 4, endsAt: null, remaining: 15 * MINUTE, length: 15 * MINUTE })).toBe(
      "Focus done · 4 of 4",
    );
    expect(doneTitle({ phase: "work", cycle: 2, endsAt: null, remaining: 25 * MINUTE, length: 25 * MINUTE })).toBe("Break done");
  });
});
