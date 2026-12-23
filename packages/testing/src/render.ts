import { join } from "node:path";
import { Connection } from "./connection.ts";
import { nodePorts } from "./node-ports.ts";
import type { Ports } from "./ports.ts";
import type {
  DisplayInfo,
  HostEvent,
  Node,
  NotchState,
  Permission,
  PluginError,
  PluginLog,
  RenderFrame,
  Slot,
  UiValue,
} from "./protocol.ts";
import { byLabel, byText, type Element, latest, single, uiEvent } from "./queries.ts";

/** The entry point names a project may use, in the order they are looked for (as `notcho build`). */
const ENTRIES = ["src/index.tsx", "src/index.ts", "src/index.jsx", "src/index.js"];

export interface RenderOptions {
  /** The display plugins are on; by default a 14" MacBook Pro. */
  display?: DisplayInfo;
  /** What the user granted each plugin, by id. A plugin left out is granted everything its manifest declares. */
  permissions?: Partial<Record<string, Permission[]>>;
}

/** Plugins running in a test host. */
export interface Rendered {
  /** The plugins' ids, in the order given. */
  plugins: string[];
  /** Every frame the plugins rendered, in order. */
  frames: RenderFrame[];
  errors: PluginError[];
  logs: PluginLog[];
  /** The notch's state, from the last state frame: `idle` until the first. */
  readonly state: NotchState["type"];
  /** A slot's current tree; `plugin` defaults to the first plugin given. */
  getTree(slot: Slot, plugin?: string): Node | null;
  /** The one element whose text (a `Text`'s value, a `Button`'s label) is `text`, or matches it. */
  getByText(text: string | RegExp): Element;
  /** The one element whose accessibility label, else label or placeholder, is `label`, or matches it. */
  getByLabel(label: string | RegExp): Element;
  /** Each action resolves once the plugins it reached have settled. Pressing what isn't visible, or can't be pressed, rejects. */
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
  /** A click outside the open panel. */
  collapse(): Promise<void>;
  pressHotkey(): Promise<void>;
  /** Stops the test host, which unloads the plugins. */
  unmount(): Promise<void>;
}

interface Built {
  manifest: { id: string; permissions?: Permission[] };
  bundle: string;
}

/** Builds each plugin project (a folder with a `notcho.json`), starts a test host and loads them in order. */
export async function render(plugin: string | string[], options: RenderOptions = {}, ports: Ports = nodePorts()): Promise<Rendered> {
  const built: Built[] = [];
  for (const project of [plugin].flat()) built.push(await build(project, ports));
  const connection = new Connection(ports.spawn(ports.env.NOTCHO_TEST_HOST ?? "notcho-test-host", []));
  try {
    await connection.request("hello", { versions: [1] });
    if (options.display) await connection.request("test.setDisplays", { displays: [options.display] });
    for (const { manifest, bundle } of built) {
      const permissions = options.permissions?.[manifest.id] ?? manifest.permissions ?? [];
      await connection.request("test.grant", { plugin: manifest.id, permissions });
      await connection.request("dev.load", { manifest, bundle }).catch((error: Error) => {
        throw new Error(`${manifest.id} failed to load: ${error.message}`);
      });
    }
  } catch (error) {
    await connection.close();
    throw error;
  }
  const plugins = built.map(({ manifest }) => manifest.id);
  // The test host's own display is named "built-in" (spec §17).
  const display = options.display?.id ?? "built-in";
  const views = () => latest(connection.frames);
  const send = (event: HostEvent) => connection.request("host.event", event);
  const pointer = (kind: Extract<HostEvent, { type: "pointer" }>["value"]["kind"]) => send({ type: "pointer", value: { display, kind } });
  const state = () => connection.states.at(-1)?.state.type ?? "idle";
  const fire = (element: Element, handler: string, value: UiValue) =>
    send({ type: "uiEvent", value: uiEvent(element, handler, value, state()) });
  return {
    plugins,
    frames: connection.frames,
    errors: connection.errors,
    logs: connection.logs,
    get state() {
      return state();
    },
    getTree: (slot, plugin = plugins[0]) => views().find((view) => view.plugin === plugin)?.slots[slot] ?? null,
    getByText: (text) => single(byText(views(), text), `text ${shown(text)}`, views()),
    getByLabel: (label) => single(byLabel(views(), label), `label ${shown(label)}`, views()),
    press: async (element) => fire(element, "onPress", null),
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
    collapse: () => pointer({ type: "clickOutside" }),
    pressHotkey: () => send({ type: "hotkey", value: { display } }),
    unmount: async () => void (await connection.close()),
  };
}

const shown = (wanted: string | RegExp) => (typeof wanted === "string" ? JSON.stringify(wanted) : String(wanted));

async function build(project: string, ports: Ports): Promise<Built> {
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
  const result = await ports.run("bun", ["build", entry, "--target", "browser", "--format", "esm"], project);
  if (result.code !== 0) throw new Error(`Building ${project} failed:\n${(result.stderr || result.stdout).trim()}`);
  return { manifest, bundle: result.stdout };
}
