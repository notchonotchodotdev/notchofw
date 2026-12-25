import { describe, expect, it } from "vitest";
import { contains, pathOf, shapeOf } from "../src/notch/shape.ts";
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

  it("takes a negative radius as none, as the host does", () => {
    expect(pathOf({ x: 0, y: 0, width: 20, height: 12, top: -4, bottom: -2 })).toBe(
      "M 0 0 A 0 0 0 0 1 0 0 L 0 12 A 0 0 0 0 0 0 12 L 20 12 A 0 0 0 0 0 20 12 L 20 0 A 0 0 0 0 1 20 0 Z",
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

/** The host's NotchShapeTests, point for point: hit testing follows the shape as drawn (§9.1). */
describe("contains", () => {
  // A compact notch with a 14 pt bottom radius and 8 pt concave ears at the top.
  const compact = { x: 600, y: 0, width: 300, height: 32, top: 8, bottom: 14 };
  const inside = (shape: typeof compact, x: number, y: number) => contains(shape, { x, y });

  it.each([
    [750, 16, true], // the middle
    [600, 0, true], // the top-left corner: half-open, so in
    [600, 16, true], // on the left edge
    [900, 16, false], // on the right edge: out, as Rect.contains (§6.1)
    [750, 32, false], // on the bottom edge
    [899.75, 16, true], // just inside, fractional
    [599.75, 16, false], // just outside, beside the ear
    [750, -0.01, false], // above the screen edge
  ])("is half-open at the frame's edges: (%d, %d) is in: %s", (x, y, expected) => {
    expect(inside(compact, x, y)).toBe(expected);
  });

  it.each([
    [601, 31, false], // the bottom-left corner, cut away by the radius
    [899, 31, false], // the bottom-right one
    [605, 27, true], // inside the bottom-left arc
    [614, 32 - 14 - 0.5, true], // above where the arc starts
    [750, 31, true], // the bottom edge's straight part, between the arcs
    [600, 18, true], // exactly on the arc: in
    [895, 27, true], // inside the bottom-right arc
  ])("rounds the bottom corners: (%d, %d) is in: %s", (x, y, expected) => {
    expect(inside(compact, x, y)).toBe(expected);
  });

  it.each([
    [599, 0.5, true], // the ear joins the screen edge
    [592, 0, true], // exactly on the ear's arc, where it meets the screen edge: in
    [901, 0.5, true], // the right ear, by the body
    [593, 7, false], // the concave cut-out under the left ear
    [906, 7, false], // under the right ear
    [907, 0.5, false], // the right ear's thin outer tip, under its curve
    [900, 0.5, true], // the right ear starts where the body's half-open edge stops
    [908, 0, false], // and ends half-open too
    [591.9, 0, false], // beyond the ear
    [599, 8, false], // below the ear, beside the body
  ])("adds concave ears at the top: (%d, %d) is in: %s", (x, y, expected) => {
    expect(inside(compact, x, y)).toBe(expected);
  });

  it.each([
    [4, 38],
    [96, 38],
    [-4, 2],
    [104, 2],
  ])("takes a point exactly on an arc, (%d, %d), as in", (x, y) => {
    // Radius 10 puts whole points exactly on the arcs (6-8-10 triangles).
    expect(inside({ x: 0, y: 0, width: 100, height: 40, top: 10, bottom: 10 }, x, y)).toBe(true);
  });

  it("is the frame without radii", () => {
    const plain = { x: 0, y: 0, width: 10, height: 10, top: 0, bottom: 0 };
    expect(inside(plain, 0, 9.99)).toBe(true);
    expect(inside(plain, 9.99, 9.99)).toBe(true);
    expect(inside(plain, -0.01, 0)).toBe(false);
  });

  it("clamps the radii as the drawing does", () => {
    // A negative top is none; the bottom is at most half the width.
    const pill = { x: 0, y: 0, width: 20, height: 100, top: -5, bottom: 500 };
    expect(inside(pill, -0.5, 0)).toBe(false);
    expect(inside(pill, 10, 99.5)).toBe(true);
    expect(inside(pill, 0.5, 90)).toBe(true);
    expect(inside(pill, 0.5, 99)).toBe(false);
    // The ears take the whole height, so the bottom corners are square.
    const flat = { x: 0, y: 0, width: 100, height: 4, top: 50, bottom: 50 };
    expect(inside(flat, 0, 3.99)).toBe(true);
    expect(inside(flat, -3.9, 0)).toBe(true);
    expect(inside(flat, -4.1, 0)).toBe(false);
    // The bottom corners get what the ears leave of the sides: 12, not 14.
    const shared = { x: 0, y: 0, width: 100, height: 32, top: 20, bottom: 14 };
    expect(inside(shared, 0, 20)).toBe(true);
    expect(inside(shared, 0, 19)).toBe(true);
    expect(inside(shared, 0.5, 21)).toBe(true);
  });

  it("an empty shape holds nothing", () => {
    expect(inside({ x: 0, y: 0, width: 0, height: 32, top: 8, bottom: 0 }, 0, 0)).toBe(false);
    expect(inside({ x: 0, y: 0, width: 100, height: 0, top: 8, bottom: 0 }, 0, 0)).toBe(false);
  });
});
