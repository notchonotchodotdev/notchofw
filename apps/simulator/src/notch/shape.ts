import type { StateFrame } from "../protocol.ts";

/** The notch's outline: its frame and its corner radii (spec §15.5). */
export interface Shape {
  x: number;
  y: number;
  width: number;
  height: number;
  /** The concave top corners' radius, curving out to the screen edge. */
  top: number;
  bottom: number;
}

/** The host defaults (§9.1), for an appearance that leaves a radius out: concave shoulders at the top. */
const DEFAULTS = { compact: { top: 8, bottom: 14 }, expanded: { top: 14, bottom: 32 } };

/** The shape a state frame asks for: the expanded corners from expanding to expanded, else the compact ones. */
export function shapeOf({ frame, state, appearance }: StateFrame): Shape {
  const open = state.type === "expanding" || state.type === "expanded";
  const kind = open ? "expanded" : "compact";
  const corners = { ...DEFAULTS[kind], ...appearance.cornerRadius?.[kind] };
  return { ...frame, top: corners.top, bottom: corners.bottom };
}

/** The SVG path of `shape`: concave top corners joining the screen edge, rounded bottom corners. */
export function pathOf({ x, y, width: w, height: h, top, bottom }: Shape): string {
  if (w <= 0 || h <= 0) return "";
  const t = Math.min(top, h);
  const b = Math.min(bottom, w / 2, h - t);
  const [right, base] = [x + w, y + h];
  return [
    `M ${x - t} ${y} Q ${x} ${y} ${x} ${y + t}`,
    `L ${x} ${base - b} Q ${x} ${base} ${x + b} ${base}`,
    `L ${right - b} ${base} Q ${right} ${base} ${right} ${base - b}`,
    `L ${right} ${y + t} Q ${right} ${y} ${right + t} ${y} Z`,
  ].join(" ");
}
