import { icons } from "lucide";
import curated from "../../../../crates/notcho-protocol/generated/icons.json" with { type: "json" };

const SVG = "http://www.w3.org/2000/svg";
const LUCIDE: Record<string, string | undefined> = Object.fromEntries(Object.entries(curated).map(([name, { lucide }]) => [name, lucide]));
// shortcut: names are looked up at run time, so every Lucide icon is bundled (~0.5 MB); generate a curated module if page size matters.
const GLYPHS: Record<string, (typeof icons)[keyof typeof icons] | undefined> = icons;
const FRAME = {
  viewBox: "0 0 24 24",
  fill: "none",
  stroke: "currentColor",
  "stroke-width": "2",
  "stroke-linecap": "round",
  "stroke-linejoin": "round",
  width: "100%",
  height: "100%",
};

/** Names whose SF Symbol is solid where Lucide has only the outline: drawn filled in the current colour. */
const FILLED = new Set(["circle-filled"]);

const pascal = (name: string) => name.replace(/(?:^|-)([a-z0-9])/g, (_, c: string) => c.toUpperCase());

function svgElement(document: Document, tag: string, attrs: Record<string, string | number | undefined>) {
  const el = document.createElementNS(SVG, tag);
  for (const [key, value] of Object.entries(attrs)) el.setAttribute(key, String(value));
  return el;
}

/** The Lucide glyph of a curated icon name (§10.4, the same list the Mac app maps to SF Symbols); none outside it. */
export function glyph(document: Document, name: string): SVGElement[] {
  const lucide = Object.hasOwn(LUCIDE, name) ? LUCIDE[name] : undefined;
  const nodes = lucide && GLYPHS[pascal(lucide)];
  if (!nodes) return [];
  const svg = svgElement(document, "svg", { ...FRAME, ...(FILLED.has(name) && { fill: "currentColor" }), "data-lucide": lucide });
  svg.append(...nodes.map(([tag, attrs]) => svgElement(document, tag, attrs)));
  return [svg];
}
