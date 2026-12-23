import { describe, expect, it } from "vitest";
import { closest } from "../src/suggest.ts";

describe("closest", () => {
  const commands = ["build", "validate", "dev", "doctor", "pack", "test"];

  it.each([
    ["biuld", "build"],
    ["buidl", "build"],
    ["valdate", "validate"],
    ["valiadte", "validate"],
    ["dve", "dev"],
    ["tset", "test"],
    ["--jsno", "--json"],
  ])("suggests %s → %s", (typo, expected) => {
    expect(closest(typo, [...commands, "--json"])).toBe(expected);
  });

  it("suggests nothing when every candidate is too far away", () => {
    expect(closest("deploy", commands)).toBeUndefined();
    expect(closest("xyz", ["build"])).toBeUndefined();
    expect(closest("anything", [])).toBeUndefined();
  });

  it("allows two edits for short words and a third of the length for long ones", () => {
    expect(closest("ab", ["abcd"])).toBe("abcd");
    expect(closest("ab", ["abcde"])).toBeUndefined();
    expect(closest("validaxx", ["validate"])).toBe("validate");
    expect(closest("validxxx", ["validate"])).toBeUndefined();
    expect(closest("abcdefxyz", ["abcdefghi"])).toBe("abcdefghi");
    expect(closest("abcdewxyz", ["abcdefghi"])).toBeUndefined();
    expect(closest("abcdefghi", ["abcxyzghi"])).toBe("abcxyzghi");
  });

  it("prefers the closer of two candidates and the first of two equally close ones", () => {
    expect(closest("pak", ["pick", "pack"])).toBe("pack");
    expect(closest("tes", ["test", "tea"])).toBe("test");
  });
});
