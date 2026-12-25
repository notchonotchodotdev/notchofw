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

/** The radii `shape` can hold, as the host clamps them: the top at most the height, the bottom at most half the width and what the top's curves leave of the sides. */
function radii({ width, height, top, bottom }: Shape) {
  const t = Math.min(Math.max(top, 0), height);
  return { t, b: Math.min(Math.max(bottom, 0), width / 2, height - t) };
}

/**
 * The SVG path of `shape`: concave top corners joining the screen edge, rounded bottom corners, each a circular arc
 * of its radius like the host's fillets (NotchShape.outline).
 */
export function pathOf(shape: Shape): string {
  const { x, y, width: w, height: h } = shape;
  if (w <= 0 || h <= 0) return "";
  const { t, b } = radii(shape);
  const [right, base] = [x + w, y + h];
  // Sweep 1 turns clockwise on screen (the concave ears), 0 anticlockwise (the bottom corners).
  const arc = (r: number, sweep: 0 | 1, toX: number, toY: number) => `A ${r} ${r} 0 0 ${sweep} ${toX} ${toY}`;
  return [
    `M ${x - t} ${y} ${arc(t, 1, x, y + t)}`,
    `L ${x} ${base - b} ${arc(b, 0, x + b, base)}`,
    `L ${right - b} ${base} ${arc(b, 0, right, base - b)}`,
    `L ${right} ${y + t} ${arc(t, 1, right + t, y)} Z`,
  ].join(" ");
}

/**
 * Whether `point` is on the shape as drawn (§9.1), as the host's NotchShape.contains decides: half-open like the
 * core's `Rect.contains` (§6.1), with a point exactly on an arc in. An empty shape, drawn as nothing, holds nothing.
 */
export function contains(shape: Shape, point: { x: number; y: number }): boolean {
  const { x, y, width, height } = shape;
  const [px, py] = [point.x, point.y];
  if (width <= 0 || height <= 0 || py < y || py >= y + height) return false;
  const { t, b } = radii(shape);
  const [right, base] = [x + width, y + height];
  const away = (cx: number, cy: number) => Math.hypot(px - cx, py - cy);
  if (px >= x && px < right) {
    if (py < base - b) return true;
    if (px < x + b) return away(x + b, base - b) <= b;
    if (px > right - b) return away(right - b, base - b) <= b;
    return true;
  }
  // An ear fills the square beside the body's top corner outside the circle it is cut by.
  if (py >= y + t) return false;
  if (px >= x - t && px < x) return away(x - t, y + t) >= t;
  if (px >= right && px < right + t) return away(right + t, y + t) >= t;
  return false;
}
