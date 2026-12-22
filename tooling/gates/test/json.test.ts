import { describe, expect, it } from "vitest";
import { isObject, parseJson } from "../src/json.ts";

describe("isObject", () => {
  it("accepts plain objects only", () => {
    expect(isObject({ a: 1 })).toBe(true);
    expect(isObject({})).toBe(true);
    for (const value of [[], null, undefined, "x", 1, true]) expect(isObject(value)).toBe(false);
  });
});

describe("parseJson", () => {
  it("returns the parsed value", () => {
    expect(parseJson('{"a":[1]}')).toEqual({ a: [1] });
    expect(parseJson("null")).toBeNull();
  });

  it("returns undefined for text that is not JSON", () => {
    expect(parseJson("{")).toBeUndefined();
    expect(parseJson("")).toBeUndefined();
  });
});
