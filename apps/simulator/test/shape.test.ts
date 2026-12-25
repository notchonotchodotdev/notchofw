import { describe, expect, it } from "vitest";
import { pathOf, shapeOf } from "../src/notch/shape.ts";
import { state } from "./frames.ts";

describe("shapeOf", () => {
  it("takes the frame and the compact corners while not expanded", () => {
    const frame = {
      ...state(1, "idle"),
      appearance: { cornerRadius: { compact: { top: 4, bottom: 10 }, expanded: { top: 6, bottom: 30 } } },
    };
    expect(shapeOf(frame)).toEqual({ x: 662, y: 0, width: 188, height: 32, top: 4, bottom: 10 });
  });

  it("takes the expanded corners while expanding or expanded", () => {
    for (const type of ["expanding", "expanded"] as const) {
      const frame = {
        ...state(1),
        state: { type, value: { openedBy: { type: "click" }, focused: false } },
        appearance: { cornerRadius: { compact: { top: 4, bottom: 10 }, expanded: { top: 6, bottom: 30 } } },
      } as unknown as Parameters<typeof shapeOf>[0];
      expect(shapeOf(frame)).toMatchObject({ top: 6, bottom: 30 });
    }
  });

  it("falls back to the host defaults: concave tops 8 and 14, bottoms 14 and 32", () => {
    expect(shapeOf(state(1))).toMatchObject({ top: 8, bottom: 14 });
    const expanded = {
      ...state(1),
      state: { type: "expanded", value: { openedBy: { type: "click" }, focused: false } },
    } as unknown as Parameters<typeof shapeOf>[0];
    expect(shapeOf(expanded)).toMatchObject({ top: 14, bottom: 32 });
  });
});

describe("pathOf", () => {
  it("is a rectangle with rounded bottom corners when the top radius is 0", () => {
    expect(pathOf({ x: 10, y: 0, width: 100, height: 30, top: 0, bottom: 8 })).toBe(
      "M 10 0 A 0 0 0 0 1 10 0 L 10 22 A 8 8 0 0 0 18 30 L 102 30 A 8 8 0 0 0 110 22 L 110 0 A 0 0 0 0 1 110 0 Z",
    );
  });

  it("curves concave top corners out to join the screen edge, each corner a circular arc like the host's fillets", () => {
    expect(pathOf({ x: 10, y: 0, width: 100, height: 30, top: 6, bottom: 8 })).toBe(
      "M 4 0 A 6 6 0 0 1 10 6 L 10 22 A 8 8 0 0 0 18 30 L 102 30 A 8 8 0 0 0 110 22 L 110 6 A 6 6 0 0 1 116 0 Z",
    );
  });

  it("clamps radii to what the shape can hold", () => {
    // The top radius is at most the height; the bottom one at most half the width and what the top curve leaves.
    expect(pathOf({ x: 0, y: 0, width: 20, height: 12, top: 4, bottom: 50 })).toBe(
      "M -4 0 A 4 4 0 0 1 0 4 L 0 4 A 8 8 0 0 0 8 12 L 12 12 A 8 8 0 0 0 20 4 L 20 4 A 4 4 0 0 1 24 0 Z",
    );
    expect(pathOf({ x: 0, y: 0, width: 20, height: 6, top: 50, bottom: 2 })).toBe(
      "M -6 0 A 6 6 0 0 1 0 6 L 0 6 A 0 0 0 0 0 0 6 L 20 6 A 0 0 0 0 0 20 6 L 20 6 A 6 6 0 0 1 26 0 Z",
    );
  });

  it("a narrow shape's bottom corners meet in the middle", () => {
    expect(pathOf({ x: 0, y: 0, width: 20, height: 40, top: 0, bottom: 15 })).toBe(
      "M 0 0 A 0 0 0 0 1 0 0 L 0 30 A 10 10 0 0 0 10 40 L 10 40 A 10 10 0 0 0 20 30 L 20 0 A 0 0 0 0 1 20 0 Z",
    );
  });

  it("an empty shape draws nothing", () => {
    expect(pathOf({ x: 0, y: 0, width: 0, height: 32, top: 0, bottom: 14 })).toBe("");
    expect(pathOf({ x: 0, y: 0, width: 100, height: 0, top: 0, bottom: 14 })).toBe("");
  });
});
