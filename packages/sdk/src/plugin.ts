import { hostChanged, notch, type PlatformInfo, platformOf, preferences } from "./apis.ts";
import type { Child } from "./element.ts";
import { HandlerTable } from "./handlers.ts";
import { bindHost } from "./host.ts";
import { HOT_STATE, restoring, type Saved, snapshot } from "./hot.ts";
import type {
  CompactSize,
  DisplayInfo,
  ExpandedSize,
  HostApi,
  LoadInfo,
  NotchAppearance,
  Permission,
  Preferences,
  PublicState,
  RenderFrame,
  Slot,
  UiEvent,
} from "./protocol.ts";
import { BRIDGE_ABI } from "./protocol.ts";
import { Root } from "./reconciler.ts";
import { batch, type Defer } from "./scheduler.ts";
import { keptStores, restoreStores } from "./stores.ts";

/**
 * This SDK's version, as `PluginContext.sdkVersion` reports it. A literal, not an import of package.json, which every
 * plugin would then bundle whole; a test keeps it equal to package.json's `version`.
 */
export const SDK_VERSION: string = "0.0.0";

/** The bridge ABI this SDK speaks; `notcho build` records it as `build.abi` and the host refuses ABIs it lacks (§11.7). */
export const ABI_VERSION = BRIDGE_ABI;

/** A slot's component: it takes no props. */
export type SlotComponent = () => Child;

/** What a plugin's lifecycle hooks learn about where they run (§11.2), the platform checks included. */
export interface PluginContext extends PlatformInfo {
  plugin: LoadInfo["plugin"];
  sdkVersion: string;
  hostVersion: string;
  /** The user's preferences as they are now (`usePreferences` in components). */
  readonly preferences: Preferences;
  /** Feature detection: ask for a feature rather than compare versions. */
  supports(feature: string): boolean;
}

/** A plugin: what each slot renders, its sizes, and its lifecycle hooks (§11.2). */
export interface PluginDefinition {
  compact?: { leading?: SlotComponent; trailing?: SlotComponent };
  expanded?: SlotComponent;
  /** Default "medium" (§9.1). */
  compactSize?: CompactSize;
  /** Default "medium" (§9.1). */
  expandedSize?: ExpandedSize;
  /** Overrides of the notch's look; anything left out keeps the user's setting or the default (§9.1). */
  appearance?: NotchAppearance;
  /** Must finish within 5 s. */
  onLoad?(ctx: PluginContext): void | Promise<void>;
  /** Must finish within 1 s. */
  onUnload?(): void | Promise<void>;
  onExpand?(): void;
  onCollapse?(): void;
}

/** What the host gives the plugin at load: the core's load info, plus what the bridge adds (§13.2). */
export interface Host extends LoadInfo {
  /** Sends a frame; the core stamps its `seq` and `plugin` (§10.1). */
  render(frame: Pick<RenderFrame, "revision" | "slots">): void;
  /** Calls a host API. Throws at once when the manifest lacks its permission; else the core's reply settles it (§11.3). */
  call(api: HostApi, args: unknown): Promise<unknown>;
  /** The CLDR plural category of `n` in `locale` (`one`, `other`, …), which the sandbox can't work out without `Intl`. */
  plural(locale: string, n: number): string;
}

/** The timers the runtime needs; in the sandbox, `setTimeout` and `clearTimeout`. */
export interface Timers {
  defer: Defer;
  /** Runs `run` after `ms`; returns a function that cancels it. */
  after(ms: number, run: () => void): () => void;
}

/** A plugin bundle's default export: what the host calls, by name, through the bridge. */
export interface Plugin {
  /**
   * Binds the host APIs, gives the core the definition's sizes and appearance (as `notch.set*` calls, so the plugin's
   * own calls merge over them), runs `onLoad`, then sends the first frame with every slot. Rejects if a size is invalid
   * or `onLoad` throws or times out.
   */
  onLoad(host: Host): Promise<void>;
  /**
   * Unmounts every slot, then runs `onUnload`; resolves with the keyed stores' values as they were before it and the
   * components' hook state, which a hot reload hands the next copy (§16). Rejects if it throws or times out.
   */
  onUnload(): Promise<Record<string, unknown>>;
  onExpand(): void;
  onCollapse(): void;
  /** `slot` became visible: mounts it if it isn't, and sends its tree, which the core dropped while it was hidden (§9.5). */
  mount(slot: Slot): void;
  /** `slot` stopped being visible: unmounts it, running its effect cleanups (§9.5). */
  unmount(slot: Slot): void;
  /** The notch's state changed: `useNotchState` re-renders. */
  onStateChange(state: PublicState): void;
  /** The plugin's display changed: `useDisplay` re-renders. */
  onDisplayChange(display: DisplayInfo): void;
  /** The user changed what the plugin may use: `usePermissions` re-renders (§13.1). */
  onPermissionsChange(granted: Permission[]): void;
  /** The user changed a preference: `usePreferences` re-renders (§11.2). */
  onPreferencesChange(preferences: Preferences): void;
  /** Runs a UI event's handler; false when its id is unknown or expired, which the host ignores (§10.3). */
  dispatch(event: UiEvent): boolean;
}

const LOAD_TIMEOUT_MS = 5000;
const UNLOAD_TIMEOUT_MS = 1000;

/** The runtime behind `definePlugin`, with its timers as a port. */
export function createPlugin(definition: PluginDefinition, timers: Timers): Plugin {
  const components: [Slot, SlotComponent | undefined][] = [
    ["compactLeading", definition.compact?.leading],
    ["compactTrailing", definition.compact?.trailing],
    ["expanded", definition.expanded],
  ];
  const slots = components.filter((entry): entry is [Slot, SlotComponent] => entry[1] !== undefined);
  if (slots.length === 0)
    console.warn("This plugin defines no slots (compact.leading, compact.trailing or expanded), so it shows nothing.");

  let table = new HandlerTable();
  const roots = new Map<Slot, Root>();
  let loaded = false;

  const within = async (ms: number, hook: string, run: () => unknown) => {
    let cancel = () => {};
    const timeout = new Promise<never>((_, reject) => {
      cancel = timers.after(ms, () => reject(new Error(`${hook} didn't finish within ${ms / 1000} s.`)));
    });
    try {
      await Promise.race([run(), timeout]);
    } finally {
      cancel();
    }
  };

  let send: Host["render"] = () => {};
  const flush = (dirty: Slot[]) => {
    const mounted = dirty.filter((slot) => roots.has(slot));
    // A load with no slots still sends its (empty) first frame; renders of only unmounted slots send none.
    if (!loaded || (dirty.length > 0 && mounted.length === 0)) return;
    const frame: Pick<RenderFrame, "slots"> = { slots: {} };
    for (const slot of mounted) {
      table.slot(slot);
      frame.slots[slot] = (roots.get(slot) as Root).render();
    }
    send({ revision: table.commit(), ...frame });
  };
  const request = batch(timers.defer, flush);
  /** Mounts `slot` if it isn't, restoring what a hot reload saved (`seeds`). */
  const mount = (slot: Slot, seeds?: Map<string, Saved>) => {
    const component = slots.find(([name]) => name === slot)?.[1];
    if (component !== undefined && !roots.has(slot))
      roots.set(slot, new Root(component, table.slot(slot), () => request(slot), slot, seeds));
  };

  const ignore = () => {};
  return {
    async onLoad(host) {
      bindHost(host);
      if (host.stores !== undefined) restoreStores(host.stores);
      // The core refuses only what these checks rule out, or every notch call when it has no notch (the test host).
      const { compactSize, expandedSize, appearance } = definition;
      if (compactSize !== undefined) notch.setCompactSize(compactSize).catch(ignore);
      if (expandedSize !== undefined) notch.setExpandedSize(expandedSize).catch(ignore);
      if (appearance !== undefined) notch.setAppearance(appearance).catch(ignore);
      hostChanged.loaded(host);
      send = (frame) => host.render(frame);
      table = new HandlerTable(host.generation);
      const { features, plugin, hostVersion } = host;
      const ctx: PluginContext = {
        plugin,
        sdkVersion: SDK_VERSION,
        hostVersion,
        ...platformOf(host),
        get preferences() {
          return preferences.get();
        },
        supports: (feature) => features.includes(feature),
      };
      await within(LOAD_TIMEOUT_MS, "onLoad", () => definition.onLoad?.(ctx));
      const seeds = restoring(host.stores?.[HOT_STATE]);
      for (const [slot] of slots) mount(slot, seeds);
      loaded = true;
      try {
        flush(slots.map(([slot]) => slot));
      } catch (error) {
        if (seeds === undefined) throw error;
        // The state the last copy had doesn't fit this code: start the components afresh, as a hot restart would.
        console.warn(
          `Hot reload couldn't restore the components' state (${(error as Error).message}), so they start afresh, as after a hot restart.`,
        );
        for (const root of roots.values()) root.unmount();
        roots.clear();
        for (const [slot] of slots) mount(slot);
        flush(slots.map(([slot]) => slot));
      }
    },
    async onUnload() {
      loaded = false;
      // Saved before the unmount runs effect cleanups, which may change refs.
      const hot = snapshot(roots.values());
      for (const root of roots.values()) root.unmount();
      const kept = { ...keptStores(), ...(hot && { [HOT_STATE]: hot }) };
      await within(UNLOAD_TIMEOUT_MS, "onUnload", () => definition.onUnload?.());
      return kept;
    },
    onExpand: () => definition.onExpand?.(),
    onCollapse: () => definition.onCollapse?.(),
    mount(slot) {
      // Before load ends, onLoad mounts every slot and sends them all.
      if (!loaded) return;
      mount(slot);
      if (roots.has(slot)) request(slot);
    },
    unmount(slot) {
      roots.get(slot)?.unmount();
      roots.delete(slot);
      // The slot's tree now holds no handlers, so its old ones expire after the grace revisions.
      table.slot(slot);
    },
    onStateChange: hostChanged.state,
    onDisplayChange: hostChanged.display,
    onPermissionsChange: hostChanged.permissions,
    onPreferencesChange(changed) {
      hostChanged.preferences(changed);
      // `t()` reads the languages: every slot shows its text in the new ones.
      for (const [slot, root] of roots) {
        root.invalidate();
        request(slot);
      }
    },
    dispatch: (event) => table.dispatch(event),
  };
}

const sandboxTimers: Timers = {
  defer: (task) => {
    setTimeout(task, 0);
  },
  after: (ms, run) => {
    const id = setTimeout(run, ms);
    return () => clearTimeout(id);
  },
};

let defined = false;

/** Defines the plugin; export what it returns as the bundle's default export (§11.1). */
export function definePlugin(definition: PluginDefinition): Plugin {
  if (defined) throw new Error("definePlugin was called twice. A plugin bundle defines one plugin, as its default export.");
  defined = true;
  return createPlugin(definition, sandboxTimers);
}
