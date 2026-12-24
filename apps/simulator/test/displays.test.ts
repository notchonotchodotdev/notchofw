import { describe, expect, it } from "vitest";
import { layout, PRESETS, type PresetId } from "../src/displays.ts";

describe("display presets", () => {
  it("has every preset spec §16 lists", () => {
    expect(Object.values(PRESETS).map((p) => p.name)).toEqual([
      'MacBook Air 13"',
      'MacBook Air 15"',
      'MacBook Pro 14"',
      'MacBook Pro 16"',
      '27" without notch',
      "1080p at 1×",
      "1080p at 2×",
    ]);
  });

  it("describes a 14-inch MacBook Pro as the dev host's default display does", () => {
    expect(layout([{ id: "built-in", preset: "pro14" }])).toEqual([
      {
        id: "built-in",
        bounds: { x: 0, y: 0, width: 1512, height: 982 },
        scale: 2,
        notch: { x: 662, y: 0, width: 188, height: 32 },
        menuBarHeight: 37,
        isBuiltin: true,
      },
    ]);
  });

  it("centres each laptop's notch and gives external displays none", () => {
    for (const preset of Object.keys(PRESETS) as PresetId[]) {
      const [display] = layout([{ id: "d", preset }]);
      const { width, height, scale, notch } = PRESETS[preset];
      expect(display?.bounds).toEqual({ x: 0, y: 0, width, height });
      expect(display?.scale).toBe(scale);
      if (notch) {
        expect(display?.notch).toEqual({ x: (width - notch.width) / 2, y: 0, ...notch });
        expect(display?.menuBarHeight).toBe(37);
      } else {
        expect(display?.notch).toBeNull();
        expect(display?.menuBarHeight).toBe(24);
        expect(display?.isBuiltin).toBe(false);
      }
    }
  });

  it("sizes each laptop's notch", () => {
    const notches = (["air13", "air15", "pro14", "pro16"] as const).map((preset) => layout([{ id: "d", preset }])[0]?.notch);
    expect(notches).toEqual([
      { x: 645, y: 0, width: 180, height: 32 },
      { x: 765, y: 0, width: 180, height: 32 },
      { x: 662, y: 0, width: 188, height: 32 },
      { x: 770, y: 0, width: 188, height: 32 },
    ]);
  });

  it("puts several displays side by side, top-aligned, with only the first laptop built in", () => {
    const displays = layout([
      { id: "a", preset: "uhd27" },
      { id: "b", preset: "air13" },
      { id: "c", preset: "pro16" },
      { id: "d", preset: "hd1x" },
    ]);
    expect(displays.map((d) => [d.id, d.bounds.x, d.bounds.y, d.isBuiltin])).toEqual([
      ["a", 0, 0, false],
      ["b", 2560, 0, true],
      ["c", 4030, 0, false],
      ["d", 5758, 0, false],
    ]);
  });

  it("gives 1080p at 2× half the points at twice the scale", () => {
    const [one, two] = layout([
      { id: "a", preset: "hd1x" },
      { id: "b", preset: "hd2x" },
    ]);
    expect([one?.bounds.width, one?.bounds.height, one?.scale]).toEqual([1920, 1080, 1]);
    expect([two?.bounds.width, two?.bounds.height, two?.scale]).toEqual([960, 540, 2]);
  });
});
