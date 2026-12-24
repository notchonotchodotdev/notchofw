import type { DisplayInfo, Size } from "./protocol.ts";

/** A display the simulator can pretend to be, in points as macOS's default "looks like" resolution gives them. */
export interface Preset {
  name: string;
  width: number;
  height: number;
  scale: number;
  /** The camera housing's size; laptops only. */
  notch: Size | null;
}

// shortcut: notch sizes are close to Apple's (the 14" matches the dev host's default), not measured per model;
// measure them on hardware if a plugin's layout ever depends on the last point.
export const PRESETS = {
  air13: { name: 'MacBook Air 13"', width: 1470, height: 956, scale: 2, notch: { width: 180, height: 32 } },
  air15: { name: 'MacBook Air 15"', width: 1710, height: 1112, scale: 2, notch: { width: 180, height: 32 } },
  pro14: { name: 'MacBook Pro 14"', width: 1512, height: 982, scale: 2, notch: { width: 188, height: 32 } },
  pro16: { name: 'MacBook Pro 16"', width: 1728, height: 1117, scale: 2, notch: { width: 188, height: 32 } },
  uhd27: { name: '27" without notch', width: 2560, height: 1440, scale: 2, notch: null },
  hd1x: { name: "1080p at 1×", width: 1920, height: 1080, scale: 1, notch: null },
  hd2x: { name: "1080p at 2×", width: 960, height: 540, scale: 2, notch: null },
} satisfies Record<string, Preset>;

export type PresetId = keyof typeof PRESETS;

/** A display the user set up: a stable id, so the core keeps its notch's state when its preset changes. */
export interface SimulatedDisplay {
  id: string;
  preset: PresetId;
}

/** The menu bar under a notch is taller than a plain one. */
const MENU_BAR = { notched: 37, plain: 24 };

/**
 * The displays as the core reads them (§6.1, §15.3): side by side from the left, top-aligned, in one global space.
 * Only the first laptop is built in; a Mac has one built-in display.
 */
export function layout(displays: readonly SimulatedDisplay[]): DisplayInfo[] {
  let x = 0;
  let builtIn = false;
  return displays.map(({ id, preset }) => {
    const { width, height, scale, notch }: Preset = PRESETS[preset];
    const isBuiltin = notch !== null && !builtIn;
    builtIn ||= isBuiltin;
    const info: DisplayInfo = {
      id,
      bounds: { x, y: 0, width, height },
      scale,
      notch: notch && { x: (width - notch.width) / 2, y: 0, ...notch },
      menuBarHeight: notch ? MENU_BAR.notched : MENU_BAR.plain,
      isBuiltin,
    };
    x += width;
    return info;
  });
}
