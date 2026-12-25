import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { pathToFileURL } from "node:url";
import { type FunctionComponent, Stack, Text } from "@notcho/sdk";
import { describe, expect, it } from "vitest";
import type { Node } from "../../sdk/src/protocol.ts";
import type * as Reconciler from "../../sdk/src/reconciler.ts";
import { Badge, type BadgeProps, createTheme, defaultTheme, type Theme, ThemeProvider, useColorScheme, useTheme } from "../src/index.ts";

// The renderer from the SDK copy this package resolves `@notcho/sdk` to, so hooks and the renderer share its state
// (under Stryker the package's sandbox and the SDK it resolves are different folders).
const sdkEntry = pathToFileURL(createRequire(import.meta.url).resolve("@notcho/sdk"));
const { Root } = (await import(new URL("reconciler.ts", sdkEntry).href)) as typeof Reconciler;
const render = (component: FunctionComponent<never>) => new Root(component, () => "h").render();
const texts = (node: Node | null): unknown[] =>
  node === null ? [] : node.type === "Text" ? [node.props.value] : (node.children ?? []).flatMap(texts);

function Accent() {
  const t = useTheme();
  return <Text value={`${t.colors.accent} ${t.colors.danger} ${t.space.md}`} />;
}

it("defaultTheme holds the dark tokens of spec §11.9", () => {
  expect(defaultTheme).toEqual({
    colors: {
      foreground: "primary",
      muted: "secondary",
      subtle: "tertiary",
      accent: "accent",
      surface: "black",
      surfaceRaised: "#1c1c1e",
      border: "#38383a",
      success: "green",
      warning: "orange",
      danger: "red",
      info: "blue",
    },
    text: {
      title: { style: "headline", weight: "semibold" },
      body: { style: "body", weight: "regular" },
      label: { style: "subheadline", weight: "medium" },
      caption: { style: "caption", weight: "regular" },
    },
    space: { xs: 2, sm: 4, md: 8, lg: 12, xl: 16 },
    radius: { sm: 4, md: 8, lg: 12, full: 999 },
    size: { icon: { sm: 12, md: 16, lg: 24 }, control: { sm: 24, md: 32 } },
  });
});

describe("createTheme", () => {
  it("keeps every token a partial override leaves out", () => {
    const theme = createTheme({ colors: { accent: "purple" }, size: { icon: { lg: 28 } } });
    expect(theme).toEqual({
      ...defaultTheme,
      colors: { ...defaultTheme.colors, accent: "purple" },
      size: { ...defaultTheme.size, icon: { ...defaultTheme.size.icon, lg: 28 } },
    });
  });

  it("leaves defaultTheme unchanged", () => {
    const before = structuredClone(defaultTheme);
    createTheme({ colors: { accent: "#ff0000" }, text: { body: { weight: "bold" } } });
    expect(defaultTheme).toEqual(before);
  });

  it("returns the default theme's tokens for no overrides", () => {
    expect(createTheme({})).toEqual(defaultTheme);
  });
});

describe("ThemeProvider", () => {
  it("gives defaultTheme without a provider", () => {
    expect(texts(render(Accent))).toEqual(["accent red 8"]);
  });

  it("lets the inner provider win and keeps what it leaves out from the outer one", () => {
    function App() {
      return (
        <Stack>
          <ThemeProvider theme={{ colors: { accent: "purple", danger: "pink" } }}>
            <Accent />
            <ThemeProvider theme={{ colors: { accent: "teal" }, space: { md: 10 } }}>
              <Accent />
            </ThemeProvider>
            <Accent />
          </ThemeProvider>
          <Accent />
        </Stack>
      );
    }
    expect(texts(render(App))).toEqual(["purple pink 8", "teal pink 10", "purple pink 8", "accent red 8"]);
  });
});

it("useColorScheme is dark, since the notch always is", () => {
  function Scheme() {
    return <Text value={useColorScheme()} />;
  }
  expect(texts(render(Scheme))).toEqual(["dark"]);
});

describe("type checks (tsc in bun run check)", () => {
  it("refuses a colour that is neither a §10.5 name nor hex", () => {
    // @ts-expect-error "bleu" is not a colour name
    createTheme({ colors: { accent: "bleu" } });
    // @ts-expect-error hex starts with #
    const bad: Theme["colors"]["accent"] = "ff0000";
    const good: Theme["colors"]["accent"] = "#ff000080";
    // @ts-expect-error not a text style
    createTheme({ text: { body: { style: "huge" } } });
    // @ts-expect-error not a token
    createTheme({ space: { xxl: 32 } });
    expect([bad, good]).toHaveLength(2);
  });
});

// WCAG 2 contrast. Colour names are resolved to the values the hosts draw them with: the simulator's stylesheet,
// which mirrors macOS's dark system colours; a translucent colour is composited over the background first.
const css = readFileSync(new URL("../../../apps/simulator/src/style.css", import.meta.url), "utf8");
function rgba(color: string): [number, number, number, number] {
  const value = color.startsWith("#") ? color : (css.match(new RegExp(`--notcho-${color}: ([^;]+);`))?.[1] as string);
  const rgb = value.match(/^rgb\((\d+) (\d+) (\d+) \/ ([\d.]+)\)$/);
  if (rgb) return [Number(rgb[1]), Number(rgb[2]), Number(rgb[3]), Number(rgb[4])];
  const hex = value.match(/^#(..)(..)(..)$/) as RegExpMatchArray;
  return [Number.parseInt(hex[1] as string, 16), Number.parseInt(hex[2] as string, 16), Number.parseInt(hex[3] as string, 16), 1];
}
function luminance([r, g, b]: number[]): number {
  const [lr, lg, lb] = [r, g, b].map((c) => {
    const s = (c as number) / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  }) as [number, number, number];
  return 0.2126 * lr + 0.7152 * lg + 0.0722 * lb;
}
function contrast(foreground: string, background: string): number {
  const bg = rgba(background);
  const [r, g, b, a] = rgba(foreground);
  const fg = [r, g, b].map((c, i) => c * a + (bg[i] as number) * (1 - a));
  const [hi, lo] = [luminance(fg), luminance(bg)].sort((x, y) => y - x) as [number, number];
  return (hi + 0.05) / (lo + 0.05);
}

describe("defaultTheme contrast (WCAG AA, 4.5:1)", () => {
  it("computes contrast as WCAG does", () => {
    expect(contrast("#ffffff", "#000000")).toBeCloseTo(21, 5);
    expect(contrast("#767676", "#ffffff")).toBeCloseTo(4.54, 2);
  });

  for (const token of ["foreground", "muted"] as const) {
    for (const background of ["surface", "surfaceRaised"] as const) {
      it(`${token} on ${background}`, () => {
        expect(contrast(defaultTheme.colors[token], defaultTheme.colors[background])).toBeGreaterThanOrEqual(4.5);
      });
    }
  }
});

describe("Badge text on each tone's fill (WCAG AA, 4.5:1)", () => {
  for (const tone of ["accent", "info", "success", "warning", "danger"] as const) {
    it(tone, () => {
      const badge = render((() => <Badge value={1} tone={tone satisfies BadgeProps["tone"]} />) as FunctionComponent<never>) as Node;
      const text = badge.children?.[0] as Node;
      const [color, fill] = [(text.props as { color: string }).color, (badge.props as { background: string }).background];
      expect(contrast(color, fill)).toBeGreaterThanOrEqual(4.5);
    });
  }
});
