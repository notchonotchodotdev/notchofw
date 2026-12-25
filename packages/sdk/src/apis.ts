import { call, loaded } from "./host.ts";
import type {
  CompactSize,
  DisplayInfo,
  Environment,
  ExpandedSize,
  ExpandOptions,
  LoadInfo,
  NotchAppearance,
  Permission,
  Platform,
  Preferences,
  PublicState,
  SizePreset,
} from "./protocol.ts";
import { createStore, useStore } from "./stores.ts";

const presets: Record<SizePreset, true> = { small: true, medium: true, large: true };

/** Throws a TypeError unless `size` is a preset or an object with a number for each of `dimensions`. */
function checkSize(api: string, size: unknown, dimensions: readonly string[]) {
  const valid =
    typeof size === "string"
      ? (presets as Record<string, boolean | undefined>)[size] === true
      : typeof size === "object" && size !== null && dimensions.every((d) => typeof (size as Record<string, unknown>)[d] === "number");
  if (!valid)
    throw new TypeError(`${api} takes "small", "medium", "large" or { ${dimensions.join(", ")} } in points; got ${JSON.stringify(size)}.`);
}

const done = async (reply: Promise<unknown>) => {
  await reply;
};

/** The notch, as the plugin controls it (§11.3). Sizes and appearance are clamped by the host (§9.1). */
export const notch = {
  /** Asks to own the notch, or gives it up (§9.3). */
  setActive: (active: boolean): Promise<void> => done(call("notch.setActive", active)),
  /** Expands the notch without user action (requires `notch.alert`, §9.4); resolves whether it was shown. */
  expand: (options: ExpandOptions = {}): Promise<boolean> => call("notch.expand", options).then((shown) => shown === true),
  /** Collapses the notch, if this plugin's page is visible. */
  collapse: (): Promise<void> => done(call("notch.collapse", null)),
  setExpandedSize(size: ExpandedSize): Promise<void> {
    checkSize("notch.setExpandedSize", size, ["width", "height"]);
    return done(call("notch.setExpandedSize", size));
  },
  setCompactSize(size: CompactSize): Promise<void> {
    checkSize("notch.setCompactSize", size, ["width"]);
    return done(call("notch.setCompactSize", size));
  },
  /** Merged over the current appearance, animated. */
  setAppearance: (appearance: NotchAppearance): Promise<void> => done(call("notch.setAppearance", appearance)),
};

/** Clipboard text; both need a user gesture (§11.3). */
export const clipboard = {
  /** Requires `clipboard.read`; an empty string when the clipboard has no text. */
  readText: (): Promise<string> => call("clipboard.readText", null).then((text) => (typeof text === "string" ? text : "")),
  /** Requires `clipboard.write`. */
  writeText: (text: string): Promise<void> => done(call("clipboard.writeText", text)),
};

/** Opens an `https:` or `mailto:` link (requires `openUrl` and a user gesture). */
export const openUrl = (url: string): Promise<void> => done(call("openUrl", url));

/** What a plugin learns about its display. */
export interface Display {
  width: number;
  height: number;
  scale: number;
  hasNotch: boolean;
}

const toDisplay = ({ bounds, scale, notch }: DisplayInfo): Display => ({
  width: bounds.width,
  height: bounds.height,
  scale,
  hasNotch: notch !== null,
});

// A record, so a state added to the protocol fails to compile until it is listed.
const states: Record<PublicState, true> = { hidden: true, compact: true, peek: true, expanded: true };
/** Whether this SDK knows `state`: a newer core's new state reads as `compact` at load and is ignored after (§21). */
const known = (state: PublicState) => (states as Record<string, boolean | undefined>)[state] === true;

const noSave = () => {};
const notchState = createStore<PublicState>(() => loaded("useNotchState").state, noSave);
const display = createStore<Display>(() => toDisplay(loaded("useDisplay").display), noSave);
const granted = createStore<Permission[]>(() => loaded("usePermissions").granted, noSave);
export const preferences = createStore<Preferences>(() => loaded("usePreferences").preferences, noSave);

/** What the runtime calls when the core reports a change, and once at load (`loaded`). */
export const hostChanged = {
  loaded(info: LoadInfo) {
    notchState.set(known(info.state) ? info.state : "compact");
    hostChanged.display(info.display);
    hostChanged.permissions(info.granted);
    hostChanged.preferences(info.preferences);
  },
  state(state: PublicState) {
    if (known(state)) notchState.set(state);
  },
  display: (info: DisplayInfo) => display.set(toDisplay(info)),
  permissions: (permissions: Permission[]) => granted.set(permissions),
  preferences: (changed: Preferences) => preferences.set(changed),
};

/**
 * The OS the plugin runs as and what runs it (§11.2). Use them for an OS's conventions (labels, shortcuts, look), and
 * `supports(feature)` for what the host can do. Each is an open string: on an OS or environment this SDK doesn't know,
 * every check is false (§21).
 */
export interface PlatformInfo {
  /** One of `Platform`, or one a newer host added since: handle the others too. */
  platform: Platform | (string & Record<never, never>);
  /** One of `Environment`, or one a newer host added since. */
  environment: Environment | (string & Record<never, never>);
  isMacOS: boolean;
  isWindows: boolean;
  isLinux: boolean;
  /** The simulator (`notcho dev`), emulating `platform`. */
  isSimulator: boolean;
  /** A test host (`@notcho/test`), running as `platform`. */
  isTest: boolean;
}

/** The checks for a load info's platform and environment. */
export const platformOf = ({ platform, environment }: Pick<LoadInfo, "platform" | "environment">): PlatformInfo => ({
  platform,
  environment,
  isMacOS: platform === "macos",
  isWindows: platform === "windows",
  isLinux: platform === "linux",
  isSimulator: environment === "simulator",
  isTest: environment === "test",
});

/** The OS the plugin runs as and what runs it; neither changes while it runs. */
export const usePlatform = (): PlatformInfo => platformOf(loaded("usePlatform"));

/** The notch's state as plugins see it, re-rendering when it changes. */
export const useNotchState = (): PublicState => useStore(notchState);

/** The plugin's display, re-rendering when it changes. */
export const useDisplay = (): Display => useStore(display);

/** The permissions the plugin declares that the user granted, re-rendering when the user changes them (§13.1). */
export const usePermissions = (): Permission[] => useStore(granted);

/**
 * The user's preferences (§11.2): their languages, the layout direction, Reduce Motion, Increase Contrast and light or
 * dark mode, re-rendering when the user changes one. Read-only: the user sets them in the OS.
 */
export const usePreferences = (): Preferences => useStore(preferences);
