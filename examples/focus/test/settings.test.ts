import { describe, expect, it } from "vitest";
import { LIMITS, restoreLengths, withLength } from "../src/settings.ts";
import { DEFAULT_LENGTHS } from "../src/timer.ts";

const MINUTE = 60_000;

describe("the Focus settings: the lengths (NOT-158)", () => {
  it("offers whole minutes: focus 5–60, a short break 1–30, a long break 5–45", () => {
    expect(LIMITS).toEqual({ work: { min: 5, max: 60 }, shortBreak: { min: 1, max: 30 }, longBreak: { min: 5, max: 45 } });
  });

  it("keeps stored lengths, the shortest and longest included", () => {
    const shortest = { work: 5 * MINUTE, shortBreak: MINUTE, longBreak: 5 * MINUTE };
    expect(restoreLengths(shortest)).toEqual(shortest);
    const longest = { work: 60 * MINUTE, shortBreak: 30 * MINUTE, longBreak: 45 * MINUTE };
    expect(restoreLengths(longest)).toEqual(longest);
    expect(restoreLengths(DEFAULT_LENGTHS)).toBe(DEFAULT_LENGTHS);
  });

  it.each([
    ["nothing", undefined],
    ["null", null],
    ["a number", 25],
    ["an empty object", {}],
  ])("takes the defaults for %s", (_, value) => {
    expect(restoreLengths(value)).toEqual(DEFAULT_LENGTHS);
  });

  it.each([
    ["below its shortest", 4 * MINUTE],
    ["above its longest", 61 * MINUTE],
    ["not whole minutes", 25 * MINUTE + 1],
    ["not a number", "25"],
    ["not finite", Number.NaN],
  ])("takes the default for one length %s, keeping the others", (_, work) => {
    expect(restoreLengths({ work, shortBreak: 7 * MINUTE, longBreak: 20 * MINUTE })).toEqual({
      work: 25 * MINUTE,
      shortBreak: 7 * MINUTE,
      longBreak: 20 * MINUTE,
    });
  });

  it("sets one length from a slider's minutes, rounded and held to its range", () => {
    expect(withLength(DEFAULT_LENGTHS, "work", 40)).toEqual({ ...DEFAULT_LENGTHS, work: 40 * MINUTE });
    expect(withLength(DEFAULT_LENGTHS, "shortBreak", 7.4)).toEqual({ ...DEFAULT_LENGTHS, shortBreak: 7 * MINUTE });
    expect(withLength(DEFAULT_LENGTHS, "shortBreak", 0)).toEqual({ ...DEFAULT_LENGTHS, shortBreak: MINUTE });
    expect(withLength(DEFAULT_LENGTHS, "longBreak", 99)).toEqual({ ...DEFAULT_LENGTHS, longBreak: 45 * MINUTE });
    expect(withLength(DEFAULT_LENGTHS, "work", 5)).toEqual({ ...DEFAULT_LENGTHS, work: 5 * MINUTE });
    expect(withLength(DEFAULT_LENGTHS, "work", 60)).toEqual({ ...DEFAULT_LENGTHS, work: 60 * MINUTE });
  });
});
