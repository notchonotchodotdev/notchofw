import { Stack, Text } from "@notcho/sdk";
import { describe, expect, it } from "vitest";
import { variants } from "../src/index.ts";

const badge = variants({
  base: { padding: 4, radius: 8 },
  variants: {
    tone: { accent: { background: "accent" }, danger: { background: "red", borderColor: "pink", borderWidth: 1 } },
    size: { sm: { padding: 2 }, md: {} },
  },
  defaults: { tone: "accent" },
});

describe("variants", () => {
  it("applies the defaults over the base", () => {
    expect(badge()).toEqual({ padding: 4, radius: 8, background: "accent" });
  });

  it("applies the chosen values in the variants' order, later over earlier and over the base", () => {
    expect(badge({ tone: "danger", size: "sm" })).toEqual({
      padding: 2,
      radius: 8,
      background: "red",
      borderColor: "pink",
      borderWidth: 1,
    });
  });

  it("leaves a variant with no default and no choice out", () => {
    const text = variants({ base: { style: "body" }, variants: { emphasis: { strong: { weight: "bold" } } } });
    expect(text()).toEqual({ style: "body" });
    expect(text({ emphasis: "strong" })).toEqual({ style: "body", weight: "bold" });
  });

  it("falls back to the default for a value passed as undefined", () => {
    expect(badge({ tone: undefined } as never)).toEqual(badge());
  });

  it("returns a new object each call, leaving the config unchanged", () => {
    const first = badge();
    first.padding = 2;
    expect(badge().padding).toBe(4);
  });

  it("types its result so it spreads into the primitive", () => {
    const label = variants({
      base: { style: "body" },
      variants: { tone: { muted: { color: "secondary" }, strong: { weight: "bold" } } },
    });
    const node = (
      <Stack {...badge({ tone: "danger" })}>
        <Text {...label({ tone: "strong" })} value="hi" />
      </Stack>
    );
    expect(node).toBeTruthy();
  });

  it("rejects unknown variants and values at compile time (tsc in bun run check)", () => {
    // @ts-expect-error "warning" is not a tone
    badge({ tone: "warning" });
    // @ts-expect-error "shape" is not a variant
    badge({ shape: "round" });
    // @ts-expect-error a default must be one of the variant's values
    variants({ base: {}, variants: { tone: { a: {} } }, defaults: { tone: "b" } });
    expect(true).toBe(true);
  });
});
