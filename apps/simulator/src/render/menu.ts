/** A box in the window, in px. */
export interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** The space between a Menu's trigger and its popup, in px. */
const GAP = 4;

/**
 * Where a Menu's popup of `size` opens for its trigger at `trigger`, in a window of `view` (§10.5): below the trigger at its
 * start edge (the right one in a right-to-left language), above it when there is no room below, and held inside the
 * window's edges, as an `NSMenu` keeps itself on screen over the notch's edge.
 */
export function menuPosition(
  trigger: Box,
  size: { width: number; height: number },
  view: { width: number; height: number },
  rightToLeft: boolean,
) {
  const start = rightToLeft ? trigger.x + trigger.width - size.width : trigger.x;
  const below = trigger.y + trigger.height + GAP;
  return {
    left: Math.max(0, Math.min(start, view.width - size.width)),
    top: below + size.height <= view.height ? below : Math.max(0, trigger.y - GAP - size.height),
  };
}
