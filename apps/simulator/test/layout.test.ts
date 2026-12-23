import { describe, expect, it } from "vitest";
import { color, px } from "../src/render/layout.ts";

describe("layout values", () => {
  it("colours: semantic names are CSS variables, hex as it is, none is empty", () => {
    expect(color("teal")).toBe("var(--notcho-teal)");
    expect(color("#abc")).toBe("#abc");
    expect(color(undefined)).toBe("");
  });

  it("points are CSS pixels; none is empty", () => {
    expect(px(3)).toBe("3px");
    expect(px(undefined)).toBe("");
  });
});
