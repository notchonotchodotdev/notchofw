import type { Host, Timers } from "../src/plugin.ts";
import type { DisplayInfo, HostApi, HostApiPermissions, Permission, Preferences, RenderFrame } from "../src/protocol.ts";

export type Frame = Pick<RenderFrame, "revision" | "slots">;

/** An error as the bridge makes it: a plain `Error` with the name the core sent (§13.2). */
export function named(name: string, message: string): Error {
  const error = new Error(message);
  error.name = name;
  return error;
}

const needs: HostApiPermissions = {
  "notch.setActive": null,
  "notch.expand": "notch.alert",
  "notch.collapse": null,
  "notch.setExpandedSize": null,
  "notch.setCompactSize": null,
  "notch.setAppearance": null,
  "storage.set": "storage",
  "storage.delete": "storage",
  fetch: "network",
  "fetch.abort": "network",
  "clipboard.readText": "clipboard.read",
  "clipboard.writeText": "clipboard.write",
  openUrl: "openUrl",
};

export const builtIn: DisplayInfo = {
  id: "built-in",
  bounds: { x: 0, y: 0, width: 1512, height: 982 },
  scale: 2,
  notch: { x: 656, y: 0, width: 200, height: 32 },
  menuBarHeight: 32,
  isBuiltin: true,
};

/** The test host's fixed preferences. */
export const english: Preferences = {
  languages: ["en"],
  layoutDirection: "ltr",
  reduceMotion: false,
  increaseContrast: false,
  colorScheme: "light",
};

export const everyPermission: Permission[] = ["notch.alert", "storage", "network", "clipboard.read", "clipboard.write", "openUrl"];

/**
 * A host that behaves like the bridge and the core: a call whose permission the manifest lacks throws at once; any
 * other is recorded and answered by `replies` (null by default) on a later microtask.
 */
export function fakeHost(options: { declared?: Permission[]; stored?: Record<string, unknown>; quotaBytes?: number } = {}) {
  const declared = options.declared ?? everyPermission;
  const frames: Frame[] = [];
  const calls: [HostApi, unknown][] = [];
  const replies = new Map<HostApi, (args: unknown) => unknown>();
  const plurals: [string, number][] = [];
  const host: Host = {
    plugin: { id: "dev.notcho.timer", version: "1.2.0" },
    hostVersion: "1.0.0",
    platform: "macos",
    environment: "test",
    features: ["haptics"],
    generation: 3,
    storage: declared.includes("storage")
      ? { values: { ...(options.stored ?? { visits: 4 }) }, quotaBytes: options.quotaBytes ?? 100 }
      : null,
    granted: declared,
    preferences: english,
    state: "compact",
    display: builtIn,
    render: (frame) => frames.push(frame),
    plural(locale, n) {
      plurals.push([locale, n]);
      return n === 1 ? "one" : "other";
    },
    call(api, args) {
      const permission = needs[api];
      if (permission !== null && !declared.includes(permission))
        throw named(
          "PermissionNotDeclaredError",
          `${api} needs the \`${permission}\` permission: add \`${permission}\` to permissions in notcho.json`,
        );
      calls.push([api, args]);
      return Promise.resolve().then(() => (replies.get(api) ?? (() => null))(args));
    },
  };
  return {
    host,
    frames,
    calls,
    replies,
    /** Each plural category the plugin asked for: the locale and the number. */
    plurals,
    /** Makes the core reject every later call to `api` with an error named `name`. */
    reject(api: HostApi, name: string, message = `${name} from the core`) {
      replies.set(api, () => {
        throw named(name, message);
      });
    },
  };
}

/** Timers that only fire when the test says so. */
export function fakeTimers() {
  const tasks: (() => void)[] = [];
  const timeouts: { ms: number; run: () => void; cancelled: boolean }[] = [];
  const timers: Timers = {
    defer: (task) => tasks.push(task),
    after: (ms, run) => {
      const timeout = { ms, run, cancelled: false };
      timeouts.push(timeout);
      return () => {
        timeout.cancelled = true;
      };
    },
  };
  return { timers, tasks, timeouts, nextTask: () => (tasks.shift() as () => void)() };
}
