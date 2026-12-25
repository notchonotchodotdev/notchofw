import { join } from "node:path";
import { BUNDLE_FLAGS, ENTRIES } from "./bundling.ts";
import { type Alert, Connection } from "./connection.ts";
import { environment, flavored, type Target } from "./environment.ts";
import { nodePorts } from "./node-ports.ts";
import type { Ports } from "./ports.ts";
import type {
  DevLoad,
  DisplayInfo,
  HostEvent,
  Node,
  NotchState,
  Permission,
  Platform,
  PlatformSet,
  PluginError,
  PluginLog,
  Preferences,
  RenderFrame,
  Slot,
  UiValue,
  VisiblePlugins,
} from "./protocol.ts";
import { accessibilityWarnings, byLabel, byText, type Element, latest, single, uiEvent } from "./queries.ts";

export interface RenderOptions {
  /** The display plugins are on; by default a 14" MacBook Pro. */
  display?: DisplayInfo;
  /** What the user granted each plugin, by id. A plugin left out is granted everything its manifest declares. */
  permissions?: Partial<Record<string, Permission[]>>;
  /** The user's settings, as in notcho's settings file (spec §15.6); the rest keep their defaults. */
  settings?: Settings;
  /** The responses `fetch` gets; a request none matches fails the action it happened in. */
  fetch?: FetchMock[];
  /** The text on the clipboard. */
  clipboard?: string;
  /** What each plugin's store holds when it loads, by id. */
  storage?: Partial<Record<string, Record<string, unknown>>>;
  /** The wall time plugins' `Date` reads from the start, `onLoad` included; by default the Unix epoch. */
  clock?: Date;
  /** The OS plugins run as (`usePlatform`, the context's `platform`); by default `"macos"`, whatever OS runs the test. */
  platform?: Platform;
  /**
   * The user's preferences (`usePreferences`); the rest keep the test host's fixed ones: English, left to right,
   * light, Reduce Motion and Increase Contrast off.
   */
  preferences?: Partial<Preferences>;
  /** The mode plugins build in, whose .env files they read; by default `notcho test --mode`'s, else `"development"`. */
  mode?: string;
  /** The flavor of `notcho.config.ts` plugins build as; by default `notcho test --flavor`'s, else none. */
  flavor?: string;
}

/** The response requests to `url` get: for `method`, or any method when left out. The latest mock that matches wins. */
export interface FetchMock {
  url: string;
  method?: string;
  /** 200 by default. */
  status?: number;
  headers?: Record<string, string>;
  body?: string;
}

/** The settings a user can change (spec §15.6), as stored. */
export interface Settings {
  display?: "builtIn" | "main" | "all" | { id: string };
  hotkey?: { key: string; modifiers: ("control" | "option" | "shift" | "command")[] };
  compactWidth?: number;
  hideInFullScreen?: boolean;
  hideFromSharing?: boolean;
  priorityOrder?: string[];
  enabledPlugins?: string[];
}

/** Plugins running in a test host. */
export interface Rendered {
  /** The plugins' ids, in the order given. */
  plugins: string[];
  /** Every frame the plugins rendered, in order. */
  frames: RenderFrame[];
  errors: PluginError[];
  logs: PluginLog[];
  /** Every alert the plugins asked for with `notch.expand`, in order: shown, queued, expired or refused. */
  alerts: Alert[];
  /** The notch's state, from the last state frame: `idle` until the first. */
  readonly state: NotchState["type"];
  /** Whose compact slots and page the notch shows (spec §9.5), from the last state frame: nobody's until the first. */
  readonly visible: VisiblePlugins;
  /** Each control in the current trees that VoiceOver has no name for (§19), with its path and plugin. */
  readonly accessibilityWarnings: string[];
  /** A slot's current tree; `plugin` defaults to the first plugin given. */
  getTree(slot: Slot, plugin?: string): Node | null;
  /** The one element whose text (a `Text`'s value, a `Button`'s label) is `text`, or matches it. */
  getByText(text: string | RegExp): Element;
  /** The one element whose accessibility label, else label or placeholder, is `label`, or matches it. */
  getByLabel(label: string | RegExp): Element;
  /** Each action resolves once the plugins it reached have settled. Pressing what isn't visible, or can't be pressed, rejects. A `MenuItem` is chosen, as from its open menu. */
  press(element: Element): Promise<void>;
  /** Sets a `Toggle`; by default to the opposite of its value. */
  toggle(element: Element, value?: boolean): Promise<void>;
  /** Moves a `Slider` to `value`, then lets go (`onCommit`, if it has one). */
  slide(element: Element, value: number): Promise<void>;
  /** Types `text` into a `TextField`, as its whole new value. */
  type(element: Element, text: string): Promise<void>;
  /** The pointer enters the notch. */
  hover(): Promise<void>;
  /** The pointer enters the notch and clicks it. */
  expand(): Promise<void>;
  /** The pointer leaves the notch and clicks outside the open panel. */
  collapse(): Promise<void>;
  pressHotkey(): Promise<void>;
  /** Lets `ms` of virtual time pass: each timer due meanwhile fires at its own time, in order. Asleep, none fires until `wake()`. */
  advanceTime(ms: number): Promise<void>;
  /** Sets the wall clock plugins' `Date` reads, as the user or NTP does; timers keep their deadlines. */
  setClock(date: Date): Promise<void>;
  /** The Mac goes to sleep: the notch hides and plugins' timers stop. */
  sleep(): Promise<void>;
  /** The Mac wakes: timers that fell due while asleep fire once each, in order. */
  wake(): Promise<void>;
  lockScreen(): Promise<void>;
  unlockScreen(): Promise<void>;
  /** A full-screen app shows on the notch's display, or stops showing. */
  setFullScreen(on: boolean): Promise<void>;
  /** Replaces the displays, and loaded plugins hear of it; the core picks the notch's display (spec §15.3), which input then goes to. */
  setDisplays(displays: DisplayInfo[]): Promise<void>;
  /** The user changes preferences; the rest go back to the test host's fixed ones. Plugins re-render without remounting. */
  setPreferences(preferences: Partial<Preferences>): Promise<void>;
  mockFetch(mock: FetchMock): Promise<void>;
  /** The clipboard's text: what the test set, or a plugin last copied; `null` when empty. */
  readonly clipboard: string | null;
  setClipboard(text: string | null): Promise<void>;
  /** Grants `permissions` to a plugin (the first by default), on top of its grants. */
  grant(permissions: Permission[], plugin?: string): Promise<void>;
  /** Takes `permissions` back from a plugin (the first by default). */
  deny(permissions: Permission[], plugin?: string): Promise<void>;
  /** Stops the test host, which unloads the plugins. */
  unmount(): Promise<void>;
}

interface Built {
  manifest: { id: string; permissions?: Permission[] };
  bundle: string;
  /** The message catalogs in `locales/` (spec §11.2), base64 by package path, as `dev.load` carries files. */
  assets: Record<string, string>;
}

/** A message catalog's file name: a language tag and `.json`, as the core takes them (spec §12.1). */
const CATALOG = /^[A-Za-z]{2,3}(-[A-Za-z0-9]{1,8})*\.json$/;

/** How to start the test host: `NOTCHO_TEST_HOST`, else `notcho test-host` from the @notcho/cli `project` has installed. */
function testHost(project: string, ports: Ports): string[] {
  const named = ports.env.NOTCHO_TEST_HOST;
  if (named !== undefined) return [named];
  const cli = ports.resolvePackage("@notcho/cli", project);
  if (cli === undefined) {
    throw new Error(
      `@notcho/cli isn't installed in ${project}: add it to devDependencies (it runs the test host), or set NOTCHO_TEST_HOST to a test host.`,
    );
  }
  const manifest = join(cli, "package.json");
  const bin = (JSON.parse(ports.readText(manifest) ?? "{}") as { bin?: { notcho?: unknown } }).bin?.notcho;
  if (typeof bin !== "string") throw new Error(`${manifest} has no notcho command: reinstall @notcho/cli.`);
  // The CLI finds the native binary for this platform (notcho.exe on Windows); no shell, so spaces pass as they are.
  return [ports.runtime, join(cli, bin), "test-host"];
}

/** Builds each plugin project (a folder with a `notcho.json`), starts a test host and loads them in order. */
export async function render(plugin: string | string[], options: RenderOptions = {}, ports: Ports = nodePorts()): Promise<Rendered> {
  const projects = [plugin].flat();
  const [command, ...args] = testHost(projects[0] as string, ports);
  const built: Built[] = [];
  // `notcho test --mode/--flavor` passes them to the tests in the environment.
  const target = { mode: options.mode ?? ports.env.NOTCHO_MODE, flavor: options.flavor ?? ports.env.NOTCHO_FLAVOR };
  for (const project of projects) built.push(await build(project, target, ports));
  const connection = new Connection(ports.spawn(command as string, args));
  const grants = new Map<string, Permission[]>();
  const grant = (plugin: string, permissions: Permission[]) => {
    grants.set(plugin, permissions);
    return connection.request("test.grant", { plugin, permissions });
  };
  try {
    await connection.request("hello", { versions: [1] });
    if (options.clock) await connection.request("test.setClock", { wall: wallTime(options.clock, "clock") });
    if (options.platform) await connection.request("test.setPlatform", { platform: options.platform } satisfies PlatformSet);
    if (options.preferences) await connection.request("test.setPreferences", options.preferences);
    if (options.display) await connection.request("test.setDisplays", { displays: [options.display] });
    if (options.settings) await connection.request("test.setSettings", options.settings);
    for (const mock of options.fetch ?? []) await connection.request("test.mockFetch", fetchMock(mock));
    if (options.clipboard !== undefined) {
      connection.clipboard = options.clipboard;
      await connection.request("test.setClipboard", { text: options.clipboard });
    }
    for (const { manifest, bundle, assets } of built) {
      const values = options.storage?.[manifest.id];
      if (values) await connection.request("test.setStorage", { plugin: manifest.id, values });
      await grant(manifest.id, options.permissions?.[manifest.id] ?? manifest.permissions ?? []);
      const load: DevLoad = Object.keys(assets).length > 0 ? { manifest, bundle, assets } : { manifest, bundle };
      await connection.request("dev.load", load).catch((error: Error) => {
        throw new Error(`${manifest.id} failed to load: ${error.message}`);
      });
    }
  } catch (error) {
    await connection.close();
    throw error;
  }
  const plugins = built.map(({ manifest }) => manifest.id);
  // The test host's own display is named "built-in" (spec §17).
  let first = options.display?.id ?? "built-in";
  // Input goes where the core put the notch, as its last state frame says; the first display until one does.
  const display = () => connection.states.at(-1)?.display ?? first;
  const views = () => latest(connection.frames);
  const send = (event: HostEvent) => connection.request("host.event", event);
  const system = (value: Extract<HostEvent, { type: "system" }>["value"]) => send({ type: "system", value });
  const pointer = (kind: Extract<HostEvent, { type: "pointer" }>["value"]["kind"]) =>
    send({ type: "pointer", value: { display: display(), kind } });
  const state = () => connection.states.at(-1)?.state.type ?? "idle";
  // Before the first state frame the notch shows nobody's trees.
  const visible = () => connection.states.at(-1)?.visible ?? { compact: null, page: null, pages: [] };
  const fire = (element: Element, handler: string, value: UiValue) =>
    send({ type: "uiEvent", value: uiEvent(element, handler, value, { state: state(), visible: visible() }) });
  return {
    plugins,
    frames: connection.frames,
    errors: connection.errors,
    logs: connection.logs,
    alerts: connection.alerts,
    get state() {
      return state();
    },
    get visible() {
      return visible();
    },
    get accessibilityWarnings() {
      return accessibilityWarnings(views());
    },
    getTree: (slot, plugin = plugins[0]) => views().find((view) => view.plugin === plugin)?.slots[slot] ?? null,
    getByText: (text) => single(byText(views(), text), `text ${shown(text)}`, views()),
    getByLabel: (label) => single(byLabel(views(), label), `label ${shown(label)}`, views()),
    press: async (element) => fire(element, element.node.type === "MenuItem" ? "onSelect" : "onPress", null),
    toggle: async (element, value) => fire(element, "onChange", value ?? !(element.node.props as { value: boolean }).value),
    async slide(element, value) {
      await fire(element, "onChange", value);
      if (element.node.handlers?.onCommit !== undefined) await fire(element, "onCommit", value);
    },
    type: async (element, text) => fire(element, "onChange", text),
    hover: () => pointer({ type: "enter" }),
    async expand() {
      await pointer({ type: "enter" });
      await pointer({ type: "click", value: { x: 0, y: 0 } });
    },
    async collapse() {
      // As on a real Mac, the pointer leaves the notch before it clicks outside, so alerts aren't held for it (§9.4.5).
      await pointer({ type: "exit" });
      await pointer({ type: "clickOutside" });
    },
    pressHotkey: () => send({ type: "hotkey", value: { display: display() } }),
    async advanceTime(ms) {
      if (!Number.isSafeInteger(ms) || ms < 0) throw new Error(`advanceTime takes a whole number of ms, 0 or more, not ${ms}.`);
      await connection.request("test.advanceTime", { ms });
    },
    async setClock(date) {
      await connection.request("test.setClock", { wall: wallTime(date, "setClock") });
    },
    sleep: () => system({ type: "willSleep" }),
    wake: () => system({ type: "didWake" }),
    lockScreen: () => system({ type: "screenLocked" }),
    unlockScreen: () => system({ type: "screenUnlocked" }),
    setFullScreen: (on) => system({ type: "fullScreenChanged", value: { display: display(), on } }),
    mockFetch: (mock) => connection.request("test.mockFetch", fetchMock(mock)),
    get clipboard() {
      return connection.clipboard;
    },
    async setClipboard(text) {
      connection.clipboard = text;
      await connection.request("test.setClipboard", { text });
    },
    grant: (permissions, plugin = plugins[0] as string) => grant(plugin, [...new Set([...(grants.get(plugin) ?? []), ...permissions])]),
    deny: (permissions, plugin = plugins[0] as string) =>
      grant(
        plugin,
        (grants.get(plugin) ?? []).filter((p) => !permissions.includes(p)),
      ),
    async setDisplays(displays) {
      await connection.request("test.setDisplays", { displays });
      // The host refuses an empty list, so there is a first.
      first = (displays[0] as DisplayInfo).id;
    },
    setPreferences: async (preferences) => void (await connection.request("test.setPreferences", preferences)),
    unmount: async () => void (await connection.close()),
  };
}

/** A mock as the test host takes it: the response as the bridge carries it, the body in base64. */
const fetchMock = ({ url, method, status = 200, headers = {}, body = "" }: FetchMock) => ({
  url,
  method,
  response: { status, headers: Object.entries(headers), body: Buffer.from(body).toString("base64") },
});

/** `date` as the test host's wall time, ms since 1970; `option` names what took it when it is invalid. */
function wallTime(date: Date, option: string): number {
  const wall = date.getTime();
  if (Number.isNaN(wall)) throw new Error(`${option} takes a valid Date, not ${date}.`);
  return wall;
}

const shown = (wanted: string | RegExp) => (typeof wanted === "string" ? JSON.stringify(wanted) : String(wanted));

async function build(project: string, target: Target, ports: Ports): Promise<Built> {
  const manifestPath = join(project, "notcho.json");
  const text = ports.readText(manifestPath);
  if (text === undefined) throw new Error(`No notcho.json in ${project}: render takes the folder of a plugin project.`);
  let manifest: Built["manifest"];
  try {
    manifest = JSON.parse(text) as Built["manifest"];
  } catch {
    throw new Error(`${manifestPath} is not valid JSON.`);
  }
  const entry = ENTRIES.map((name) => join(project, ...name.split("/"))).find((path) => ports.exists(path));
  if (entry === undefined) throw new Error(`${project} has no entry point: ${ENTRIES.slice(0, -1).join(", ")} or ${ENTRIES.at(-1)}.`);
  const failed = (output: string) => new Error(`Building ${project} failed:\n${output.trim()}`);
  const env = await environment(project, target, "development", ports);
  if ("error" in env) throw failed(env.error);
  const result = await ports.run("bun", ["build", entry, ...BUNDLE_FLAGS, ...env.flags], project);
  if (result.code !== 0) throw failed(result.stderr || result.stdout);
  const locales = join(project, "locales");
  const assets = Object.fromEntries(
    ports
      .list(locales)
      .filter((name) => CATALOG.test(name))
      .map((name) => [`locales/${name}`, Buffer.from(ports.readText(join(locales, name)) as string).toString("base64")]),
  );
  return { manifest: flavored(manifest, env.flavor) as Built["manifest"], bundle: result.stdout, assets };
}
