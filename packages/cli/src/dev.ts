import { basename, join } from "node:path";
import { fileURLToPath } from "node:url";
import type { Target } from "@notcho/test/environment";
import { type AppLink, connectApp } from "./app.ts";
import { build, TARGET_FLAGS, targetOf } from "./build.ts";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import { readAssets } from "./pack.ts";
import type { Ports, Process } from "./ports.ts";
import { inProject, MANIFEST, OUT_DIR } from "./project.ts";

const TITLE = "notcho dev";
/** The simulator page shipped in the CLI package: apps/simulator builds it there, and packing the CLI builds it first. */
export const BUNDLED_UI = fileURLToPath(new URL("../simulator", import.meta.url));
/** The plugins `--fixtures` adds, bundled with the CLI, to try priority and alerts against (§16). */
export const FIXTURES = ["compact", "alert", "persistent"].map((name) => fileURLToPath(new URL(`../fixtures/${name}`, import.meta.url)));
/** How long a burst of file changes may go quiet before the plugin is rebuilt. */
const QUIET_MS = 100;
/** Dev host stops in a row (without becoming ready in between) that are restarted. */
const RESTARTS = 3;
const NOT_FOUND = 127;
/** Folders whose changes don't touch the plugin's sources: the build's output, dependencies, and hidden ones. */
const IGNORED = /^(?:dist|node_modules|\.[^/]*)(?:\/|$)/;

/** The simulator UI's folder: `NOTCHO_SIMULATOR_UI`, else the bundled one. */
export const simulatorUi = (ports: Ports) => ports.env.NOTCHO_SIMULATOR_UI ?? BUNDLED_UI;
export const BUILD_UI = "bun run --cwd apps/simulator build (or set NOTCHO_SIMULATOR_UI to its folder)";

/** Why the dev host can't be run, named by `NOTCHO_DEV_HOST` or found on the PATH, and how to get it. */
export function devHostMissing(named: string | undefined): string {
  const build = "in a checkout of the notcho repository, build it with cargo build --release -p notcho-dev-host";
  return named === undefined
    ? `notcho-dev-host wasn't found: put it on the PATH or set NOTCHO_DEV_HOST to it (${build})`
    : `NOTCHO_DEV_HOST is ${named}, which can't be run: fix the path (${build})`;
}

/** `notcho dev [paths...]`: the plugins in the simulator, rebuilt and hot-reloaded on save (§16, §18). */
export function devCommand(ports: Ports): Command {
  return {
    name: "dev",
    summary: "run plugins in the simulator, rebuilding and reloading them on save",
    flags: {
      "--fixtures": "also load the built-in fixture plugins: an active compact one, an alert and a persistent one",
      "--app": "also side-load the plugins into the running notcho.app, through its developer connection (macOS)",
      "--port <number>": "serve the simulator on this port, if it is free (default: one the system picks)",
      "--no-open": "print the simulator's address without opening it in a browser",
      ...TARGET_FLAGS,
    },
    operands: { usage: "[paths...]", summary: "the plugin projects to load (default: the current one)", projects: true },
    run: (invocation) => {
      const { projects, flags, values } = invocation;
      const port = values?.get("--port");
      if (port !== undefined && !(/^\d+$/.test(port) && Number(port) >= 1 && Number(port) <= 65535)) {
        ports.err(`${TITLE}: --port takes a port number from 1 to 65535, not "${port}"`);
        return Promise.resolve(EXIT.usage);
      }
      const all = [...new Set(flags.has("--fixtures") ? [...projects, ...FIXTURES] : projects)];
      return dev(all, ports, flags.has("--app"), { port, open: !flags.has("--no-open") }, targetOf(invocation));
    },
  };
}

/** How the simulator is served: on `port` when given, and opened in a browser unless not `open`. */
interface Serve {
  port: string | undefined;
  open: boolean;
}

async function dev(projects: readonly string[], ports: Ports, toApp: boolean, serve: Serve, target: Target): Promise<number> {
  const ui = simulatorUi(ports);
  if (!ports.exists(join(ui, "index.html"))) {
    ports.err(`${TITLE}: the simulator UI isn't built: no index.html in ${ui}.`);
    ports.err(`Build it with: ${BUILD_UI}`);
    return EXIT.failure;
  }
  const seen = new Map<unknown, string>();
  for (const project of projects) {
    const id = idOf(ports.readText(inProject(project, MANIFEST)));
    const other = seen.get(id);
    if (other !== undefined) {
      ports.err(`${TITLE}: ${other} and ${project} are both ${id}; a plugin can be loaded once.`);
      return EXIT.failure;
    }
    // A missing id is the build's to report.
    if (id !== undefined) seen.set(id, project);
  }
  const app = toApp ? await connectApp(ports) : undefined;
  if (toApp && app === undefined) return EXIT.failure;
  // The fixtures ship in the CLI's install folder, which may be read-only, so each run builds them in a folder of its own.
  const temp = projects.some((project) => FIXTURES.includes(project)) ? ports.makeTempDir("notcho-fixtures-") : undefined;
  try {
    return await new Session(projects, ui, ports, temp, app, serve, target).run();
  } finally {
    if (temp !== undefined) ports.remove(temp);
  }
}

/** The manifest's `id`, if it has one. */
function idOf(manifest: string | undefined): string | undefined {
  try {
    const id: unknown = JSON.parse(manifest as string).id;
    return typeof id === "string" ? id : undefined;
  } catch {
    return undefined;
  }
}

/** One plugin's build state. */
interface Plugin {
  project: string;
  /** The folder its build goes in, when not its dist/. */
  out: string | undefined;
  /** What `dev.load` sends for its last build, if it succeeded: made once, for the dev host, the app and each restart. */
  payload: ReturnType<Session["payload"]> | undefined;
  building: boolean;
  /** Files changed during the running build, so it builds again after. */
  again: boolean;
  cancelQuiet: () => void;
}

/** One `notcho dev` run: the builds, the watchers and the dev host. */
class Session {
  private readonly plugins: Plugin[];
  // Started by `run` before anything can use it.
  private host!: Process;
  /** The first ready host's port and token, which restarts keep so an open tab reconnects (§16). */
  private address: { port: number; token: string } | undefined;
  private restarts = 0;
  private stopping = false;
  /** The project each unanswered load is for, and the id it loads as (a flavor's has its suffix), by request id. */
  private readonly loads = new Map<string, { project: string; plugin: string }>();
  private requests = 0;
  private readonly unwatch: (() => void)[] = [];
  /** The builds running, which the run waits for before the fixtures' folder is removed. */
  private readonly builds = new Set<Promise<void>>();
  // Set by `run` before the host can end the session.
  private finish!: (code: number) => void;

  private readonly ui: string;
  private readonly ports: Ports;
  /** notcho.app's session, with `--app`. */
  private readonly app: AppLink | undefined;
  private readonly serve: Serve;
  /** The mode and flavor the plugins build in; the fixtures, which have no flavors, take only the mode. */
  private readonly target: Target;
  /** The fixtures loaded since the last summary of them. */
  private fixturesLoaded: string[] = [];

  /** `temp`: where the fixtures build; set whenever one loads. */
  constructor(
    projects: readonly string[],
    ui: string,
    ports: Ports,
    temp: string | undefined,
    app: AppLink | undefined,
    serve: Serve,
    target: Target,
  ) {
    this.ui = ui;
    this.target = target;
    this.serve = serve;
    this.ports = ports;
    this.app = app;
    this.plugins = projects.map((project) => ({
      project,
      out: FIXTURES.includes(project) ? join(temp as string, basename(project)) : undefined,
      payload: undefined,
      building: false,
      again: false,
      cancelQuiet: () => {},
    }));
  }

  async run(): Promise<number> {
    for (const plugin of this.plugins) await this.build(plugin);
    for (const plugin of this.plugins) if (plugin.payload) this.app?.load(plugin.project, plugin.payload);
    const finished = new Promise<number>((resolve) => (this.finish = resolve));
    this.startHost();
    for (const plugin of this.plugins) this.unwatch.push(this.ports.watch(plugin.project, (path) => this.changed(plugin, path)));
    void this.ports.interrupted().then(() => this.stop());
    const code = await finished;
    while (this.builds.size > 0) await Promise.all(this.builds);
    return code;
  }

  private startHost() {
    const env = this.ports.env.NOTCHO_DEV_HOST;
    const port = this.address ? String(this.address.port) : this.serve.port;
    const where = port === undefined ? [] : ["--port", port];
    // The token goes in the environment: other users can read a command line in the process list.
    const token = this.address && { NOTCHO_DEV_TOKEN: this.address.token };
    const host = this.ports.spawn(env ?? "notcho-dev-host", ["--ui", this.ui, ...where], this.ports.cwd, token);
    this.host = host;
    host.listen(
      (line) => this.heard(line),
      (code) => this.exited(code),
    );
  }

  private heard(line: string) {
    let message: { type?: unknown; id?: unknown; payload?: Record<string, unknown> };
    try {
      message = JSON.parse(line);
    } catch {
      return;
    }
    const { type, id, payload = {} } = message;
    if (type === "dev.ready") this.ready(payload);
    else if (type === "dev.load" && typeof id === "string") {
      const load = this.loads.get(id);
      if (load === undefined) return;
      this.loads.delete(id);
      if (FIXTURES.includes(load.project)) this.fixtureLoaded(load.plugin);
      else this.ports.out(`${TITLE}: loaded ${load.plugin} from ${load.project}`);
    } else if (type === "error") {
      const project = this.loads.get(String(payload.requestId))?.project;
      this.loads.delete(String(payload.requestId));
      if (project === undefined) this.ports.err(`${TITLE}: the dev host refused a message: ${payload.message}`);
      else this.ports.err(`${TITLE}: ${project} didn't load: ${payload.message}`);
    }
  }

  /** Sums up the fixtures in one line once every one that built has loaded. */
  private fixtureLoaded(id: string) {
    this.fixturesLoaded.push(id);
    const built = this.plugins.filter((plugin) => plugin.out !== undefined && plugin.payload !== undefined);
    if (this.fixturesLoaded.length < built.length) return;
    this.ports.out(`${TITLE}: loaded the fixtures ${this.fixturesLoaded.join(", ")}`);
    this.fixturesLoaded = [];
  }

  private ready(payload: Record<string, unknown>) {
    this.restarts = 0;
    if (this.address === undefined) {
      this.address = { port: Number(payload.port), token: String(payload.token) };
      void this.open(String(payload.url));
    }
    for (const plugin of this.plugins) if (plugin.payload) this.load(plugin, plugin.payload);
  }

  private async open(url: string) {
    this.ports.out(`${TITLE}: the simulator is at ${url}`);
    if (!this.serve.open) return;
    const { env, platform } = this.ports;
    if (env.CI !== undefined || (platform === "linux" && !env.DISPLAY && !env.WAYLAND_DISPLAY)) {
      this.ports.out(`${TITLE}: no browser to open here; open that address in one`);
      return;
    }
    // `start`'s first quoted argument is the window title, so the URL goes after an empty one.
    const [command, ...args] =
      platform === "darwin" ? ["open", url] : platform === "win32" ? ["cmd", "/c", "start", '""', url] : ["xdg-open", url];
    const opened = await this.ports.run(command as string, args, this.ports.cwd);
    if (opened.code !== 0) this.ports.err(`${TITLE}: couldn't open a browser; open that address in one`);
  }

  private exited(code: number) {
    if (this.stopping) return this.finish(EXIT.ok);
    if (code === NOT_FOUND) {
      this.ports.err(`${TITLE}: ${devHostMissing(this.ports.env.NOTCHO_DEV_HOST)}`);
      return this.end(EXIT.failure);
    }
    if (this.restarts === RESTARTS) {
      this.ports.err(`${TITLE}: the dev host keeps stopping; giving up`);
      return this.end(EXIT.failure);
    }
    this.restarts++;
    // The new host answers only what it is sent.
    this.loads.clear();
    this.ports.err(`${TITLE}: the dev host stopped (exit code ${code}); restarting it`);
    this.startHost();
  }

  private load(plugin: Plugin, payload: ReturnType<Session["payload"]>) {
    const id = String(++this.requests);
    this.loads.set(id, { project: plugin.project, plugin: payload.manifest.id });
    this.host.send(JSON.stringify({ v: 1, id, type: "dev.load", payload }));
  }

  /** What `dev.load` sends for a built plugin (§16). */
  private payload(plugin: Plugin) {
    const images = readAssets(plugin.project, this.ports, (file, reason) => this.ports.err(`${TITLE}: ${file}: not loaded: ${reason}`));
    const assets = Object.fromEntries([...images].map(([path, data]) => [path, Buffer.from(data).toString("base64")]));
    const read = (file: string) => this.ports.readText(join(plugin.out ?? inProject(plugin.project, OUT_DIR), file));
    return { manifest: JSON.parse(read(MANIFEST) as string), bundle: read("index.js"), sourceMap: read("index.js.map"), assets };
  }

  private changed(plugin: Plugin, path: string) {
    if (IGNORED.test(path)) return;
    plugin.cancelQuiet();
    plugin.cancelQuiet = this.ports.after(QUIET_MS, () => void this.rebuild(plugin));
  }

  private async rebuild(plugin: Plugin) {
    if (plugin.building) {
      plugin.again = true;
      return;
    }
    await this.build(plugin);
    if (this.stopping) return;
    if (plugin.payload) {
      if (this.address) this.load(plugin, plugin.payload);
      this.app?.load(plugin.project, plugin.payload);
    }
    if (plugin.again) {
      plugin.again = false;
      await this.rebuild(plugin);
    }
  }

  private async build(plugin: Plugin) {
    plugin.building = true;
    // A fixture's build speaks only when it fails: the fixtures are summed up once they load.
    const quiet = plugin.out !== undefined;
    const held: string[] = [];
    const said: string[] = [];
    const ports = {
      ...this.ports,
      out: (line: string) => {
        said.push(line);
        if (quiet) held.push(line);
        else this.ports.out(line);
      },
      err: (line: string) => {
        said.push(line);
        this.ports.err(line);
      },
    };
    const target = quiet ? { mode: this.target.mode } : this.target;
    const running = build(plugin.project, ports, plugin.out, false, target, "development").then((code) => {
      const built = code === EXIT.ok;
      if (!built) for (const line of held) this.ports.out(line);
      // A save's failed build shows over the simulator; the first builds finish before it is up.
      if (!built && this.address) this.buildFailed(plugin, said);
      plugin.payload = built ? this.payload(plugin) : undefined;
      plugin.building = false;
    });
    this.builds.add(running);
    await running;
    this.builds.delete(running);
  }

  /** Shows a failed build's output in the simulator's error overlay, as an error about the plugin when it has an id (§16). */
  private buildFailed(plugin: Plugin, said: string[]) {
    const id = idOf(this.ports.readText(inProject(plugin.project, MANIFEST)));
    const message = [`${id ?? plugin.project} didn't build; its last build keeps running`, ...said].join("\n");
    // Without an id, `plugin` is left out of the JSON.
    this.host.send(JSON.stringify({ v: 1, type: "host.notice", payload: { severity: "error", plugin: id, message } }));
  }

  /** Ctrl-C: stop watching, then let the dev host finish. */
  private stop() {
    this.stopping = true;
    this.unwatchAll();
    this.app?.close();
    this.host.close();
  }

  private end(code: number) {
    this.unwatchAll();
    this.finish(code);
  }

  private unwatchAll() {
    for (const unwatch of this.unwatch.splice(0)) unwatch();
    for (const plugin of this.plugins) plugin.cancelQuiet();
  }
}
