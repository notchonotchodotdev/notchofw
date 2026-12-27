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
import { connectStandalone } from "./standalone.ts";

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
/** What doesn't touch the plugin's build: its output, dependencies, and hidden files and folders but the `.env` files it reads. */
const IGNORED = /^(?:dist|node_modules|\.(?!env(?:\.[^/]*)?$)[^/]*)(?:\/|$)/;

/** Clears the terminal and its scrollback, then puts the cursor at the top. */
const CLEAR = "\u001b[2J\u001b[3J\u001b[H";
const KEYS_HINT = `${TITLE}: press r to hot reload, R to hot restart, o to open the simulator, c to clear, q to quit, h for help`;
const KEYS_HELP = [
  `${TITLE}: keys:`,
  "  r  hot reload: rebuild and reload the plugins, keeping their state",
  "  R  hot restart: rebuild and start them afresh (persisted storage stays)",
  "  o  open the simulator in the browser",
  "  c  clear the console",
  "  q  quit",
  "  h  show these keys",
];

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
      "--app": "also side-load the plugins into the running notcho app (notcho.app on macOS), through its developer connection",
      "--standalone": "also run the plugin in a development build of its own app, dist/<app name>.app, reloaded on save (macOS)",
      "--port <number>": "serve the simulator on this port, if it is free (default: one the system picks)",
      "--no-open": "print the simulator's address without opening it in a browser",
      "--no-keys": "don't read the keys r, R, o, c, q and h from the terminal",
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
      const standalone = flags.has("--standalone");
      const usage = !standalone
        ? undefined
        : flags.has("--app")
          ? "--standalone and --app both load the plugins into an app: use one"
          : all.length > 1 && "--standalone runs one plugin in its own app: name one project, without --fixtures";
      if (usage) {
        ports.err(`${TITLE}: ${usage}`);
        return Promise.resolve(EXIT.usage);
      }
      const serve = { port, open: !flags.has("--no-open"), keys: !flags.has("--no-keys") };
      const link = standalone ? "standalone" : flags.has("--app") ? "app" : undefined;
      return dev(all, ports, link, serve, targetOf(invocation));
    },
  };
}

/** How the simulator is served: on `port` when given, opened in a browser unless not `open`, with the terminal's keys if `keys`. */
interface Serve {
  port: string | undefined;
  open: boolean;
  keys: boolean;
}

/** Which app the plugins are loaded into besides the simulator: notcho.app (`--app`) or the plugin's own (`--standalone`). */
type Link = "app" | "standalone" | undefined;

async function dev(projects: readonly string[], ports: Ports, link: Link, serve: Serve, target: Target): Promise<number> {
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
  const app =
    link === "app"
      ? await connectApp(ports)
      : link === "standalone"
        ? await connectStandalone(projects[0] as string, ports, target)
        : undefined;
  if (typeof app === "number") return app;
  if (link === "app" && app === undefined) return EXIT.failure;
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

/** What `dev.load` sends: the build, and whether its load is a hot restart. */
type Payload = ReturnType<Session["payload"]> & { restart?: boolean };

/** One plugin's build state. */
interface Plugin {
  project: string;
  /** The folder its build goes in, when not its dist/. */
  out: string | undefined;
  /** What `dev.load` sends for its last build, if it succeeded: made once, for the dev host, the app and each restart. */
  payload: Payload | undefined;
  building: boolean;
  /** Files changed during the running build, so it builds again after. */
  again: boolean;
  /** A hot restart was asked for during the running build, so the build after it restarts. */
  restart: boolean;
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
  /**
   * The project each unanswered load is for, the id it loads as (a flavor's has its suffix) and, for a reload, when its
   * build started, by request id.
   */
  private readonly loads = new Map<string, { project: string; plugin: string; since: number | undefined }>();
  /** The simulator's address, once the dev host is first ready. */
  private url: string | undefined;
  private requests = 0;
  private readonly unwatch: (() => void)[] = [];
  /** The builds running, which the run waits for before the fixtures' folder is removed. */
  private readonly builds = new Set<Promise<void>>();
  // Set by `run` before the host can end the session.
  private finish!: (code: number) => void;

  private readonly ui: string;
  private readonly ports: Ports;
  /** The app's session: notcho.app's with `--app`, the plugin's own app's with `--standalone`. */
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
      restart: false,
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
    const keys = this.serve.keys ? this.ports.keys((key) => this.key(key)) : undefined;
    if (keys) {
      this.unwatch.push(keys);
      this.ports.out(KEYS_HINT);
    }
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
      else if (load.since === undefined) this.ports.out(`${TITLE}: loaded ${load.plugin} from ${load.project}`);
      else this.ports.out(`${TITLE}: reloaded ${load.plugin} in ${Math.round(this.ports.now() - load.since)} ms`);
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
      this.url = String(payload.url);
      void this.open(this.url, this.serve.open);
    }
    for (const plugin of this.plugins) if (plugin.payload) this.load(plugin, plugin.payload);
  }

  /** Says where the simulator is and, with `browser`, opens it in one. */
  private async open(url: string, browser: boolean) {
    this.ports.out(`${TITLE}: the simulator is at ${url}`);
    if (!browser) return;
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

  /** Loads a build into the dev host; `since`, for a reload, is when its build started. */
  private load(plugin: Plugin, payload: Payload, since?: number) {
    const id = String(++this.requests);
    this.loads.set(id, { project: plugin.project, plugin: payload.manifest.id, since });
    this.host.send(JSON.stringify({ v: 1, id, type: "dev.load", payload }));
  }

  /** A key typed in the terminal (§16): `r` hot reload, `R` hot restart, `o` open, `c` clear, `q` or Ctrl-C quit, `h` help. */
  private key(key: string) {
    const actions: Record<string, () => void> = {
      r: () => this.reloadAll(false),
      R: () => this.reloadAll(true),
      o: () => void (this.url && this.open(this.url, true)),
      c: () => this.ports.out(CLEAR),
      q: () => this.stop(),
      "\u0003": () => this.stop(),
      h: () => {
        for (const line of KEYS_HELP) this.ports.out(line);
      },
    };
    actions[key]?.();
  }

  private reloadAll(restart: boolean) {
    for (const plugin of this.plugins) void this.rebuild(plugin, restart);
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

  /** Builds the plugin and reloads it, as a hot restart with `restart` (ADR 0029). */
  private async rebuild(plugin: Plugin, restart = false) {
    if (plugin.building) {
      plugin.again = true;
      plugin.restart ||= restart;
      return;
    }
    const since = this.ports.now();
    await this.build(plugin);
    if (this.stopping) return;
    if (plugin.payload) {
      const payload = restart ? { ...plugin.payload, restart } : plugin.payload;
      if (this.address) this.load(plugin, payload, since);
      this.app?.load(plugin.project, payload);
    }
    if (plugin.again) {
      const again = plugin.restart;
      plugin.again = false;
      plugin.restart = false;
      await this.rebuild(plugin, again);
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
    const running = build(plugin.project, ports, { out: plugin.out, target, mode: "development", hot: true }).then((code) => {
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

  /**
   * Shows a failed build's output in the simulator's error overlay, as an error about the plugin when it has an id (§16):
   * the id its last build loaded as (a flavor's has its suffix), else its manifest's.
   */
  private buildFailed(plugin: Plugin, said: string[]) {
    const id: string | undefined = plugin.payload?.manifest.id ?? idOf(this.ports.readText(inProject(plugin.project, MANIFEST)));
    const message = [`${id ?? plugin.project} didn't build; its last build keeps running`, ...said].join("\n");
    // Without an id, `plugin` is left out of the JSON.
    this.host.send(JSON.stringify({ v: 1, type: "host.notice", payload: { severity: "error", plugin: id, message } }));
  }

  /** Ctrl-C or `q`: stop watching, then let the dev host finish. */
  private stop() {
    if (this.stopping) return;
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
