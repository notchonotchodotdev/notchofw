import { join } from "node:path";
import { Connection } from "./connection.ts";
import { nodePorts } from "./node-ports.ts";
import type { Ports } from "./ports.ts";
import type { DisplayInfo, Permission, PluginError, PluginLog, RenderFrame } from "./protocol.ts";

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
  return {
    plugins: built.map(({ manifest }) => manifest.id),
    frames: connection.frames,
    errors: connection.errors,
    logs: connection.logs,
    unmount: async () => void (await connection.close()),
  };
}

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
