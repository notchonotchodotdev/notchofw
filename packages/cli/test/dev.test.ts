import { readFileSync } from "node:fs";
import { dirname, isAbsolute, join, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it, vi } from "vitest";
import { HOT_FLAGS, TARGET_FLAGS } from "../src/build.ts";
import { EXIT } from "../src/cli.ts";
import { BUNDLED_UI, devCommand, FIXTURES } from "../src/dev.ts";
import { type FakeProcess, type FakeSocket, fakePorts, TEMP } from "./fakes.ts";

const work = join("/", "Users", "me", "my plugins");
const focus = join(work, "focus plugin");
const timer = join(work, "timer");
const ui = join("/", "opt", "notcho ui");
const TOKEN = "00112233445566778899aabbccddeeff";
const URL = `http://127.0.0.1:5173/?token=${TOKEN}`;
const home = join("/", "Users", "me");
const appFile = join(home, "Library", "Application Support", "dev.notchonotcho.notcho", "developer.json");
const appLoads = (socket: FakeSocket) => socket.messages().filter((m) => m.type === "dev.load");

const manifest = (id: string) => ({
  schemaVersion: 1,
  id,
  name: "Plugin",
  version: "1.0.0",
  category: "widget",
  presentation: "on-demand",
  engines: { notcho: "^1.0.0" },
});

/** Two plugin projects whose `bun build` writes a bundle naming the project, a simulator UI, and a dev host. */
function setup(
  init: {
    ids?: [string, string];
    env?: Record<string, string | undefined>;
    platform?: NodeJS.Platform;
    open?: number;
    tsc?: (project: string) => number;
    /** Files of the focus project, by project-relative path. */
    focusFiles?: Record<string, string>;
    /** A folder nothing may be written in, as a global install can be. */
    readOnly?: string;
    /** Whether the terminal is one, whose keys `press` types. */
    tty?: boolean;
  } = {},
) {
  const [focusId, timerId] = init.ids ?? ["com.example.focus", "com.example.timer"];
  const files: Record<string, string> = { [join(ui, "index.html")]: "<!doctype html>" };
  for (const [path, data] of Object.entries(init.focusFiles ?? {})) files[join(focus, ...path.split("/"))] = data;
  for (const [project, id] of [
    [focus, focusId],
    [timer, timerId],
  ] as const) {
    files[join(project, "notcho.json")] = JSON.stringify(manifest(id));
    files[join(project, "tsconfig.json")] = "{}";
    files[join(project, "src", "index.tsx")] = "export default {};";
    files[join(project, "node_modules", "@notcho", "sdk", "package.json")] = JSON.stringify({ version: "0.4.2" });
  }
  const fake = fakePorts({
    cwd: work,
    files,
    env: { NOTCHO_SIMULATOR_UI: ui, ...init.env },
    platform: init.platform ?? "darwin",
    tty: init.tty ?? false,
    run: (call) => {
      if (call.args[0] === "--version") return { stdout: "1.4.5\n" };
      if (call.args[0] === "--print") return { stdout: JSON.stringify({ flavors: { beta: { idSuffix: ".beta", mode: "beta" } } }) };
      if (call.args[0] === "x") return { code: init.tsc?.(call.cwd) ?? 0, stdout: `src/index.tsx(1,1): error TS1: broken in ${call.cwd}` };
      if (call.args[0] === "build") {
        const given = call.args[call.args.indexOf("--outdir") + 1] as string;
        const out = isAbsolute(given) ? given : join(call.cwd, given);
        if (readOnly(out)) return { code: 1, stderr: `EACCES: permission denied, mkdir '${out}'` };
        fake.files.set(join(out, "index.js"), `export default {}; // ${call.cwd}`);
        fake.files.set(join(out, "index.js.map"), "{}");
      }
      if (["open", "xdg-open", "cmd"].includes(call.command)) return { code: init.open ?? 0 };
      return undefined;
    },
  });
  const readOnly = (path: string) => init.readOnly !== undefined && `${path}${sep}`.startsWith(`${init.readOnly}${sep}`);
  const write = fake.ports.writeText;
  fake.ports.writeText = (path, text) => {
    if (readOnly(path)) throw new Error(`EACCES: permission denied, open '${path}'`);
    write(path, text);
  };
  return fake;
}

/** The CLI's own fixtures folder, inside its install folder. */
const installed = dirname(FIXTURES[0] as string);
/** Where a run's fixture is built: the run's temporary folder, then the fixture's name. */
const builtIn = (temp: string, fixture: string) => join(temp, fixture.slice(installed.length + 1));

type Fake = ReturnType<typeof setup>;

function start(fake: Fake, projects = [focus, timer], flags: string[] = [], values?: Record<string, string>) {
  const invocation = { project: projects[0] as string, projects, flags: new Set(flags), operands: [] };
  return devCommand(fake.ports).run(values ? { ...invocation, values: new Map(Object.entries(values)) } : invocation);
}

/** The fixture plugins as bundled with the CLI, with their real manifests and an installed SDK. */
function addFixtures(fake: Fake) {
  for (const fixture of FIXTURES) {
    fake.files.set(join(fixture, "notcho.json"), readFileSync(join(fixture, "notcho.json"), "utf8"));
    fake.files.set(join(fixture, "src", "index.tsx"), "export default {};");
    fake.files.set(join(fixture, "node_modules", "@notcho", "sdk", "package.json"), JSON.stringify({ version: "0.4.2" }));
  }
}

/** The dev host started `n`th (from 0), once it has. */
async function host(fake: Fake, n = 0): Promise<FakeProcess> {
  await vi.waitFor(() => expect(fake.processes.length).toBeGreaterThan(n));
  return fake.processes[n] as FakeProcess;
}

function ready(child: FakeProcess, port = 5173) {
  const url = `http://127.0.0.1:${port}/?token=${TOKEN}`;
  child.write(JSON.stringify({ v: 1, type: "dev.ready", payload: { url, port, token: TOKEN } }));
}

/** Answers every load sent so far. */
function answer(child: FakeProcess) {
  for (const { id } of child.messages()) child.write(JSON.stringify({ v: 1, type: "dev.load", id, payload: null }));
}

const loadsOf = (child: FakeProcess) => child.messages().filter((m) => m.type === "dev.load");
const manifests = (child: FakeProcess) => loadsOf(child).map((m) => m.payload.manifest as Record<string, unknown>);
const bundles = (child: FakeProcess) => loadsOf(child).map((m) => m.payload.bundle);

async function stop(fake: Fake, running: Promise<number>, child: FakeProcess) {
  fake.interrupt();
  await vi.waitFor(() => expect(child.closed).toBe(true));
  child.exit(0);
  return running;
}

describe("notcho dev (spec §16, §18)", () => {
  it("is described for --help", () => {
    const command = devCommand(setup().ports);
    expect(command.name).toBe("dev");
    expect(command.summary).toBe("run plugins in the simulator, rebuilding and reloading them on save");
    expect(command.flags).toEqual({
      "--fixtures": "also load the built-in fixture plugins: an active compact one, an alert and a persistent one",
      "--app": "also side-load the plugins into the running notcho app (notcho.app on macOS), through its developer connection",
      "--standalone": "also run the plugin in a development build of its own app, dist/<app name>.app, reloaded on save (macOS)",
      "--port <number>": "serve the simulator on this port, if it is free (default: one the system picks)",
      "--no-open": "print the simulator's address without opening it in a browser",
      "--no-keys": "don't read the keys r, R, o, c, q and h from the terminal",
      ...TARGET_FLAGS,
    });
    expect(command.operands).toEqual({
      usage: "[paths...]",
      summary: "the plugin projects to load (default: the current one)",
      projects: true,
    });
  });

  it("builds each plugin, starts the dev host, opens the simulator and side-loads the plugins", async () => {
    const fake = setup();
    const running = start(fake);
    const child = await host(fake);
    expect(child.call).toEqual({ command: "notcho-dev-host", args: ["--ui", ui], cwd: work });
    expect(fake.files.has(join(focus, "dist", "index.js"))).toBe(true);
    expect(fake.files.has(join(timer, "dist", "index.js"))).toBe(true);

    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(2));
    const [first, second] = loadsOf(child);
    expect(first).toEqual({
      v: 1,
      id: "1",
      type: "dev.load",
      payload: {
        manifest: { ...manifest("com.example.focus"), build: { sdk: "0.4.2", abi: 1 } },
        bundle: `export default {}; // ${focus}`,
        sourceMap: "{}",
        assets: {},
      },
    });
    expect(second?.payload.bundle).toBe(`export default {}; // ${timer}`);
    expect(fake.runs).toContainEqual({ command: "open", args: [URL], cwd: work });
    expect(fake.out).toContain(`notcho dev: the simulator is at ${URL}`);

    answer(child);
    expect(fake.out).toContain(`notcho dev: loaded com.example.focus from ${focus}`);
    expect(fake.out).toContain(`notcho dev: loaded com.example.timer from ${timer}`);
    // Without --fixtures only the projects named load, and no temporary folder is made.
    expect(loadsOf(child)).toHaveLength(2);
    expect(fake.temps).toEqual([]);
    expect(fake.err).toEqual([]);
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
    expect(fake.removed).toEqual([]);
  });

  it("adds the built-in fixture plugins with --fixtures, and loads them again after a dev host restart", async () => {
    const fake = setup();
    addFixtures(fake);
    const running = start(fake, [focus], ["--fixtures"]);
    const first = await host(fake);
    const [temp] = fake.temps as [string];
    for (const fixture of FIXTURES) expect(fake.files.has(join(builtIn(temp, fixture), "index.js"))).toBe(true);
    ready(first);
    await vi.waitFor(() => expect(loadsOf(first)).toHaveLength(4));
    const ids = ["com.example.focus", "dev.notcho.fixture.compact", "dev.notcho.fixture.alert", "dev.notcho.fixture.persistent"];
    expect(manifests(first).map((m) => m.id)).toEqual(ids);
    expect(manifests(first).map((m) => m.presentation)).toEqual(["on-demand", "on-demand", "on-demand", "persistent"]);
    expect(manifests(first)[2]?.permissions).toEqual(["notch.alert"]);

    first.exit(101);
    const second = await host(fake, 1);
    ready(second);
    await vi.waitFor(() => expect(manifests(second).map((m) => m.id)).toEqual(ids));
    expect(await stop(fake, running, second)).toBe(EXIT.ok);
  });

  it("builds in the development mode, or --mode's, and a --flavor of the projects (the fixtures take only the mode)", async () => {
    const mode = (fake: Fake, project: string) => fake.runs.find((c) => c.cwd === project && c.args[0] === "build")?.args;
    const plain = setup();
    addFixtures(plain);
    const running = start(plain, [focus], ["--fixtures"]);
    await stop(plain, running, await host(plain));
    expect(mode(plain, focus)).toContain('__NOTCHO_MODE__="development"');
    // Every build of a dev session signs its components, so a save keeps their state (ADR 0029).
    expect(mode(plain, focus)).toEqual(expect.arrayContaining(HOT_FLAGS));
    expect(mode(plain, FIXTURES[0] as string)).toEqual(expect.arrayContaining(HOT_FLAGS));

    const flavored = setup({ focusFiles: { "notcho.config.ts": "" } });
    addFixtures(flavored);
    const again = start(flavored, [focus], ["--fixtures"], { "--flavor": "beta" });
    const child = await host(flavored);
    expect(mode(flavored, focus)).toContain('__NOTCHO_MODE__="beta"');
    expect(mode(flavored, FIXTURES[0] as string)).toContain('__NOTCHO_MODE__="development"');
    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(4));
    expect(manifests(child)[0]?.id).toBe("com.example.focus.beta");
    answer(child);
    expect(flavored.out).toContain(`notcho dev: loaded com.example.focus.beta from ${focus}`);
    await stop(flavored, again, child);

    const qa = setup();
    addFixtures(qa);
    const third = start(qa, [focus], ["--fixtures"], { "--mode": "qa" });
    await stop(qa, third, await host(qa));
    expect(mode(qa, focus)).toContain('__NOTCHO_MODE__="qa"');
    expect(mode(qa, FIXTURES[0] as string)).toContain('__NOTCHO_MODE__="qa"');
  });

  it("reports the fixtures in one line, not their builds and loads one by one", async () => {
    const fake = setup();
    addFixtures(fake);
    const running = start(fake, [focus], ["--fixtures"]);
    const child = await host(fake);
    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(4));
    answer(child);
    expect(fake.out.filter((line) => line.includes("fixture"))).toEqual([
      "notcho dev: loaded the fixtures dev.notcho.fixture.compact, dev.notcho.fixture.alert, dev.notcho.fixture.persistent",
    ]);
    expect(fake.out.filter((line) => line.startsWith("notcho build: wrote"))).toHaveLength(1);
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
  });

  it("shows a fixture's build output when it fails, and sums up the fixtures that loaded", async () => {
    const fake = setup();
    addFixtures(fake);
    fake.files.delete(join(FIXTURES[1] as string, "src", "index.tsx"));
    const running = start(fake, [focus], ["--fixtures"]);
    const child = await host(fake);
    expect(fake.out).toContain("src/index.tsx: error: no entry point: add src/index.tsx (or .ts, .jsx, .js)");
    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(3));
    answer(child);
    expect(fake.out).toContain("notcho dev: loaded the fixtures dev.notcho.fixture.compact, dev.notcho.fixture.persistent");
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
  });

  it("asks the dev host for --port, and refuses one that isn't a port number", async () => {
    const fake = setup();
    const running = start(fake, [focus], [], { "--port": "4000" });
    const child = await host(fake);
    expect(child.call.args).toEqual(["--ui", ui, "--port", "4000"]);
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
    for (const port of ["1", "65535"]) {
      const edge = setup();
      const run = start(edge, [focus], [], { "--port": port });
      const edgeHost = await host(edge);
      expect(edgeHost.call.args).toEqual(["--ui", ui, "--port", port]);
      expect(await stop(edge, run, edgeHost)).toBe(EXIT.ok);
    }
    for (const port of ["x", "0", "65536", "1.5", "80x"]) {
      const bad = setup();
      expect(await start(bad, [focus], [], { "--port": port }), port).toBe(EXIT.usage);
      expect(bad.err).toEqual([`notcho dev: --port takes a port number from 1 to 65535, not "${port}"`]);
      expect(bad.processes).toEqual([]);
    }
  });

  it("prints the simulator's address without opening a browser with --no-open", async () => {
    const fake = setup();
    const running = start(fake, [focus], ["--no-open"]);
    const child = await host(fake);
    ready(child);
    await vi.waitFor(() => expect(fake.out).toContain(`notcho dev: the simulator is at ${URL}`));
    expect(fake.runs.filter((r) => ["open", "xdg-open", "cmd"].includes(r.command))).toEqual([]);
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
  });

  it("refuses a project whose id is a fixture's, and loads a fixture named as a path once", async () => {
    const fake = setup({ ids: ["dev.notcho.fixture.alert", "com.example.timer"] });
    addFixtures(fake);
    expect(await start(fake, [focus], ["--fixtures"])).toBe(EXIT.failure);
    expect(fake.err).toEqual([`notcho dev: ${focus} and ${FIXTURES[1]} are both dev.notcho.fixture.alert; a plugin can be loaded once.`]);
    expect(fake.processes).toEqual([]);
    expect(fake.temps).toEqual([]);

    const named = setup();
    addFixtures(named);
    const running = start(named, [FIXTURES[0] as string], ["--fixtures"]);
    const child = await host(named);
    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(3));
    await stop(named, running, child);
  });

  it("builds the fixtures in a temporary folder of the run's own, never in the read-only install folder, and removes it after", async () => {
    const fake = setup({ readOnly: installed });
    addFixtures(fake);
    const running = start(fake, [focus], ["--fixtures"]);
    const child = await host(fake);
    expect(fake.temps).toEqual([join(TEMP, "notcho-fixtures-1")]);
    const [temp] = fake.temps as [string];
    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(4));
    expect(fake.err).toEqual([]);
    expect([...fake.files.keys()].filter((file) => file.startsWith(`${installed}${sep}`) && file.includes(`${sep}dist${sep}`))).toEqual([]);
    expect(fake.files.has(join(focus, "dist", "index.js"))).toBe(true);
    const alert = FIXTURES[1] as string;
    expect(JSON.parse(fake.files.get(join(builtIn(temp, alert), "notcho.json")) as string).id).toBe("dev.notcho.fixture.alert");
    expect(bundles(child)).toEqual([focus, ...FIXTURES].map((project) => `export default {}; // ${project}`));
    expect(fake.removed).toEqual([]);

    expect(await stop(fake, running, child)).toBe(EXIT.ok);
    expect(fake.removed).toEqual([temp]);
    expect([...fake.files.keys()].filter((file) => file.startsWith(`${temp}${sep}`))).toEqual([]);
  });

  it("removes the fixtures' folder only once a build running at Ctrl-C has finished", async () => {
    const fake = setup({ readOnly: installed });
    addFixtures(fake);
    const running = start(fake, [], ["--fixtures"]);
    const child = await host(fake);
    ready(child);
    const [temp] = fake.temps as [string];
    let started = false;
    let release = () => {};
    const gate = new Promise<void>((resolve) => (release = resolve));
    const run = fake.ports.run;
    fake.ports.run = async (command, args, cwd) => {
      if (args[0] === "build") {
        started = true;
        await gate;
      }
      return run(command, args, cwd);
    };
    fake.watchers.get(FIXTURES[0] as string)?.("src/index.tsx");
    fake.tick();
    await vi.waitFor(() => expect(started).toBe(true));
    fake.interrupt();
    await vi.waitFor(() => expect(child.closed).toBe(true));
    child.exit(0);
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(fake.removed).toEqual([]);
    release();
    expect(await running).toBe(EXIT.ok);
    expect(fake.removed).toEqual([temp]);
    expect([...fake.files.keys()].filter((file) => file.startsWith(`${temp}${sep}`))).toEqual([]);
  });

  it("gives two runs at once their own fixture folders, so one ending leaves the other's alone", async () => {
    const fake = setup({ readOnly: installed });
    addFixtures(fake);
    const one = start(fake, [], ["--fixtures"]);
    const first = await host(fake);
    const two = start(fake, [], ["--fixtures"]);
    const second = await host(fake, 1);
    const [mine, theirs] = fake.temps as [string, string];
    expect(mine).not.toBe(theirs);

    // The first run ends on its own (its dev host isn't found); the second keeps its builds.
    first.exit(127);
    expect(await one).toBe(EXIT.failure);
    expect(fake.removed).toEqual([mine]);
    for (const fixture of FIXTURES) expect(fake.files.has(join(builtIn(theirs, fixture), "index.js"))).toBe(true);
    ready(second);
    await vi.waitFor(() => expect(loadsOf(second)).toHaveLength(3));
    expect(await stop(fake, two, second)).toBe(EXIT.ok);
    expect(fake.removed).toEqual([mine, theirs]);
  });

  it("finds the simulator UI and the dev host from the environment, else the bundled UI and the PATH", async () => {
    const fake = setup({ env: { NOTCHO_DEV_HOST: join("/", "bin", "dev host") } });
    const running = start(fake, [focus]);
    const child = await host(fake);
    expect(child.call.command).toBe(join("/", "bin", "dev host"));
    await stop(fake, running, child);

    const bundled = setup({ env: { NOTCHO_SIMULATOR_UI: undefined } });
    bundled.files.set(join(BUNDLED_UI, "index.html"), "");
    const again = start(bundled, [focus]);
    const bundledHost = await host(bundled);
    expect(bundledHost.call.args).toEqual(["--ui", BUNDLED_UI]);
    await stop(bundled, again, bundledHost);
  });

  it("ships the simulator page in the CLI package: its simulator folder, which it lists and builds when it is packed", () => {
    const cli = dirname(dirname(fileURLToPath(import.meta.url)));
    expect(BUNDLED_UI).toBe(join(cli, "simulator"));
    const pkg = JSON.parse(readFileSync(join(cli, "package.json"), "utf8"));
    expect(pkg.files).toContain("simulator");
    expect(pkg.scripts.prepack).toBe("bun run --cwd ../../apps/simulator build");
    const simulator = JSON.parse(readFileSync(join(cli, "..", "..", "apps", "simulator", "package.json"), "utf8"));
    expect(simulator.scripts.build).toContain("--outdir ../../packages/cli/simulator");
  });

  it("says how to build the simulator UI when it is missing", async () => {
    const fake = setup({ env: { NOTCHO_SIMULATOR_UI: join("/", "nowhere") } });
    fake.files.set(join("/", "nowhere", "src", "main.ts"), "");
    expect(await start(fake)).toBe(EXIT.failure);
    expect(fake.err).toEqual([
      `notcho dev: the simulator UI isn't built: no index.html in ${join("/", "nowhere")}.`,
      "Build it with: bun run --cwd apps/simulator build (or set NOTCHO_SIMULATOR_UI to its folder)",
    ]);
    expect(fake.processes).toEqual([]);
  });

  it("refuses two plugins with the same id, and loads a project named twice once", async () => {
    const fake = setup({ ids: ["com.example.same", "com.example.same"] });
    expect(await start(fake)).toBe(EXIT.failure);
    expect(fake.err).toEqual([`notcho dev: ${focus} and ${timer} are both com.example.same; a plugin can be loaded once.`]);
    expect(fake.processes).toEqual([]);

    const twice = setup();
    const running = start(twice, [focus, focus]);
    const child = await host(twice);
    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(1));
    await stop(twice, running, child);
  });

  it("prints the URL instead of opening a browser where there is none", async () => {
    for (const env of [{ CI: "true" }, {}]) {
      const fake = setup({ env, platform: env.CI ? "darwin" : "linux" });
      const running = start(fake, [focus]);
      const child = await host(fake);
      ready(child);
      await vi.waitFor(() => expect(fake.out).toContain(`notcho dev: the simulator is at ${URL}`));
      expect(fake.out).toContain("notcho dev: no browser to open here; open that address in one");
      expect(fake.runs.filter((r) => ["open", "xdg-open", "cmd"].includes(r.command))).toEqual([]);
      await stop(fake, running, child);
    }
  });

  it("opens the browser the platform's way, and says so when it can't", async () => {
    for (const [platform, env, command, args] of [
      ["linux", { WAYLAND_DISPLAY: "wayland-0" }, "xdg-open", [URL]],
      ["linux", { DISPLAY: ":0" }, "xdg-open", [URL]],
      ["win32", {}, "cmd", ["/c", "start", '""', URL]],
    ] as const) {
      const fake = setup({ platform, env, open: 1 });
      const running = start(fake, [focus]);
      const child = await host(fake);
      ready(child);
      await vi.waitFor(() => expect(fake.runs).toContainEqual({ command, args, cwd: work }));
      await vi.waitFor(() => expect(fake.err).toContain("notcho dev: couldn't open a browser; open that address in one"));
      await stop(fake, running, child);
    }
  });

  it("rebuilds and reloads a plugin when its files change, once per burst of changes", async () => {
    const fake = setup();
    const running = start(fake);
    const child = await host(fake);
    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(2));

    const onChange = fake.watchers.get(focus) as (path: string) => void;
    // The build's output, dependencies and hidden folders aren't sources.
    for (const path of ["dist/index.js", "node_modules/x/y.js", ".git/index", "dist"]) onChange(path);
    expect(fake.timers.size).toBe(0);
    for (const path of ["src/index.tsx", "src/view.tsx", "distance.ts"]) onChange(path);
    expect(fake.timers.size).toBe(1);
    fake.tick();
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(3));
    expect(loadsOf(child)[2]?.payload.bundle).toBe(`export default {}; // ${focus}`);
    expect(loadsOf(child)[2]?.payload).not.toHaveProperty("restart");

    // A reload says how long it took, from the rebuild's start to the answer (§16).
    fake.clock.now = 42.4;
    child.write(JSON.stringify({ v: 1, type: "dev.load", id: "3", payload: null }));
    expect(fake.out).toContain("notcho dev: reloaded com.example.focus in 42 ms");
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
  });

  it("rebuilds when a .env file changes, as the build reads them, but not for .notcho/ or other hidden files", async () => {
    const fake = setup();
    const running = start(fake);
    const child = await host(fake);
    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(2));

    const onChange = fake.watchers.get(focus) as (path: string) => void;
    for (const path of [".notcho/env.d.ts", ".DS_Store", ".envrc", ".env/x", ".git/index"]) onChange(path);
    expect(fake.timers.size).toBe(0);
    let loads = 2;
    for (const path of [".env", ".env.local", ".env.production.local"]) {
      onChange(path);
      expect(fake.timers.size, path).toBe(1);
      fake.tick();
      loads++;
      await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(loads));
    }
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
  });

  describe("keys on a terminal (§16, ADR 0029)", () => {
    const HINT = "notcho dev: press r to hot reload, R to hot restart, o to open the simulator, c to clear, q to quit, h for help";

    it("reads them only on a terminal and without --no-keys, saying which there are", async () => {
      const plain = setup();
      const quiet = start(plain);
      await stop(plain, quiet, await host(plain));
      expect(plain.out).not.toContain(HINT);

      const off = setup({ tty: true });
      const without = start(off, [focus, timer], ["--no-keys"]);
      const offHost = await host(off);
      expect(off.listening()).toBe(false);
      await stop(off, without, offHost);

      const on = setup({ tty: true });
      const running = start(on);
      const child = await host(on);
      expect(on.listening()).toBe(true);
      expect(on.out).toContain(HINT);
      expect(await stop(on, running, child)).toBe(EXIT.ok);
      expect(on.listening()).toBe(false);
    });

    it("r rebuilds every plugin and hot-reloads it; R hot-restarts it, in the simulator and notcho.app", async () => {
      const fake = setup({ tty: true, env: { HOME: home } });
      fake.files.set(appFile, JSON.stringify({ port: 4321, token: TOKEN }));
      const running = start(fake, [focus, timer], ["--app"]);
      const child = await host(fake);
      const socket = fake.sockets[0] as FakeSocket;
      ready(child);
      await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(2));
      answer(child);

      fake.press("r");
      await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(4));
      expect(
        loadsOf(child)
          .slice(2)
          .map((m) => m.payload.restart),
      ).toEqual([undefined, undefined]);
      fake.clock.now = 120;
      answer(child);
      expect(fake.out).toContain("notcho dev: reloaded com.example.focus in 120 ms");
      expect(fake.out).toContain("notcho dev: reloaded com.example.timer in 120 ms");

      fake.press("R");
      await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(6));
      expect(
        loadsOf(child)
          .slice(4)
          .map((m) => m.payload.restart),
      ).toEqual([true, true]);
      expect(
        appLoads(socket)
          .slice(-2)
          .map((m) => m.payload.restart),
      ).toEqual([true, true]);
      expect(fake.runs.filter((call) => call.args[0] === "build")).toHaveLength(6);
      expect(await stop(fake, running, child)).toBe(EXIT.ok);
    });

    it("R during a build restarts once that build is done, with the next build", async () => {
      const fake = setup({ tty: true });
      let release: (() => void) | undefined;
      const running = start(fake, [focus]);
      const child = await host(fake);
      ready(child);
      await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(1));
      const run = fake.ports.run;
      fake.ports.run = (command, args, cwd) =>
        args[0] === "build" ? new Promise((resolve) => (release = () => resolve(run(command, args, cwd)))) : run(command, args, cwd);
      fake.press("r");
      await vi.waitFor(() => expect(release).toBeDefined());
      fake.press("R");
      fake.ports.run = run;
      release?.();
      await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(3));
      expect(loadsOf(child).map((m) => m.payload.restart)).toEqual([undefined, undefined, true]);
      // The restart was one build's: a save after it reloads.
      fake.watchers.get(focus)?.("src/index.tsx");
      fake.tick();
      await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(4));
      expect(loadsOf(child)[3]?.payload.restart).toBeUndefined();
      expect(await stop(fake, running, child)).toBe(EXIT.ok);
    });

    it("o opens the simulator, even with --no-open, once there is one; c clears; h lists the keys; others do nothing", async () => {
      const fake = setup({ tty: true });
      const running = start(fake, [focus], ["--no-open"]);
      const child = await host(fake);
      fake.press("o");
      expect(fake.runs.filter((call) => call.command === "open")).toEqual([]);
      ready(child);
      await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(1));
      expect(fake.runs.filter((call) => call.command === "open")).toEqual([]);
      fake.press("o");
      await vi.waitFor(() => expect(fake.runs).toContainEqual({ command: "open", args: [URL], cwd: work }));
      const said = fake.out.length;
      fake.press("ch");
      expect(fake.out.slice(said)).toEqual([
        "\u001b[2J\u001b[3J\u001b[H",
        "notcho dev: keys:",
        "  r  hot reload: rebuild and reload the plugins, keeping their state",
        "  R  hot restart: rebuild and start them afresh (persisted storage stays)",
        "  o  open the simulator in the browser",
        "  c  clear the console",
        "  q  quit",
        "  h  show these keys",
      ]);
      fake.press("xZ ");
      expect(fake.out).toHaveLength(said + 8);
      expect(await stop(fake, running, child)).toBe(EXIT.ok);
    });

    it("q and Ctrl-C quit, as Ctrl-C's signal does", async () => {
      for (const key of ["q", "\u0003"]) {
        const fake = setup({ tty: true });
        const running = start(fake, [focus]);
        const child = await host(fake);
        fake.press(key);
        await vi.waitFor(() => expect(child.closed).toBe(true));
        expect(fake.listening()).toBe(false);
        fake.press(key);
        // Ctrl-C's signal after q (the terminal is out of raw mode) finds it stopping already.
        fake.interrupt();
        await Promise.resolve();
        child.exit(0);
        expect(await running).toBe(EXIT.ok);
      }
    });
  });

  it("sends the images notcho pack would put in the package, in base64, and says what it leaves out", async () => {
    const fake = setup({ focusFiles: { "assets/logo.png": "PNG1", "assets/icons/a.webp": "WEBP", "assets/notes.txt": "x" } });
    const running = start(fake, [focus]);
    const child = await host(fake);
    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(1));
    const base64 = (text: string) => Buffer.from(text).toString("base64");
    expect(loadsOf(child)[0]?.payload.assets).toEqual({ "assets/icons/a.webp": base64("WEBP"), "assets/logo.png": base64("PNG1") });
    expect(fake.err).toEqual(["notcho dev: assets/notes.txt: not loaded: assets/ holds PNG, JPEG, GIF and WebP images only"]);

    fake.files.set(join(focus, "assets", "logo.png"), "PNG2");
    (fake.watchers.get(focus) as (path: string) => void)("assets/logo.png");
    fake.tick();
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(2));
    expect(loadsOf(child)[1]?.payload.assets).toEqual({ "assets/icons/a.webp": base64("WEBP"), "assets/logo.png": base64("PNG2") });
    answer(child);
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
  });

  it("builds once more when files change during a build", async () => {
    const fake = setup();
    let release = () => {};
    const running = start(fake, [focus]);
    const child = await host(fake);
    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(1));
    const builds = () => fake.runs.filter((r) => r.args[0] === "build").length;

    // Hold the next type-check until released, so the build is still running when files change.
    const gate = new Promise<void>((resolve) => (release = resolve));
    const run = fake.ports.run;
    fake.ports.run = async (command, args, cwd) => {
      if (args[0] === "x") await gate;
      return run(command, args, cwd);
    };
    const onChange = fake.watchers.get(focus) as (path: string) => void;
    onChange("src/index.tsx");
    fake.tick();
    onChange("src/index.tsx");
    fake.tick();
    onChange("src/other.tsx");
    fake.tick();
    release();
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(3));
    expect(builds()).toBe(3);
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
  });

  it("doesn't load a plugin whose build fails, and loads it once a save fixes it", async () => {
    let broken = true;
    const fake = setup({ tsc: (project) => (project === focus && broken ? 2 : 0) });
    const running = start(fake);
    const child = await host(fake);
    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(1));
    expect(bundles(child)).toEqual([`export default {}; // ${timer}`]);
    expect(fake.out).toContain(`src/index.tsx:1:1: error: TS1: broken in ${focus}`);

    broken = false;
    fake.watchers.get(focus)?.("src/index.tsx");
    fake.tick();
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(2));
    expect(bundles(child)[1]).toBe(`export default {}; // ${focus}`);

    // A save that breaks it again loads nothing; the running build stays.
    broken = true;
    fake.watchers.get(focus)?.("src/index.tsx");
    fake.tick();
    await vi.waitFor(() => expect(fake.runs.filter((r) => r.args[0] === "x" && r.cwd === focus)).toHaveLength(3));
    expect(loadsOf(child)).toHaveLength(2);
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
  });

  it("shows a save's build errors over the simulator, as an error about the plugin, while its last build keeps running", async () => {
    let broken = false;
    const fake = setup({ tsc: () => (broken ? 2 : 0) });
    const running = start(fake, [focus]);
    const child = await host(fake);
    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(1));

    broken = true;
    const said = fake.out.length;
    fake.watchers.get(focus)?.("src/index.tsx");
    fake.tick();
    const notices = () => child.messages().filter((m) => m.type === "host.notice");
    await vi.waitFor(() => expect(notices()).toHaveLength(1));
    const { payload } = notices()[0] as { payload: Record<string, unknown> };
    expect(payload).toMatchObject({ severity: "error", plugin: "com.example.focus" });
    const [first, ...rest] = String(payload.message).split("\n");
    expect(first).toBe("com.example.focus didn't build; its last build keeps running");
    expect(rest).toContain(`src/index.tsx:1:1: error: TS1: broken in ${focus}`);
    // Printed once, and the same lines the notice carries.
    const printed = [`src/index.tsx:1:1: error: TS1: broken in ${focus}`, "notcho build: 1 error, 0 warnings"];
    expect(fake.out.slice(said)).toEqual(printed);
    expect(rest).toEqual(printed);
    expect(loadsOf(child)).toHaveLength(1);
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
  });

  it("names a --flavor's failed build by the id its last build loaded as", async () => {
    let broken = false;
    const fake = setup({ tsc: () => (broken ? 2 : 0), focusFiles: { "notcho.config.ts": "" } });
    const running = start(fake, [focus], [], { "--flavor": "beta" });
    const child = await host(fake);
    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(1));

    broken = true;
    fake.watchers.get(focus)?.("src/index.tsx");
    fake.tick();
    const notices = () => child.messages().filter((m) => m.type === "host.notice");
    await vi.waitFor(() => expect(notices()).toHaveLength(1));
    const { payload } = notices()[0] as { payload: Record<string, unknown> };
    expect(payload).toMatchObject({ severity: "error", plugin: "com.example.focus.beta" });
    expect(String(payload.message).split("\n")[0]).toBe("com.example.focus.beta didn't build; its last build keeps running");
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
  });

  it("shows a failed build without a plugin id as a notice of its own", async () => {
    const fake = setup({ tsc: () => 2 });
    fake.files.set(join(focus, "notcho.json"), "{");
    const running = start(fake, [focus]);
    const child = await host(fake);
    ready(child);
    fake.watchers.get(focus)?.("src/index.tsx");
    fake.tick();
    const notices = () => child.messages().filter((m) => m.type === "host.notice");
    await vi.waitFor(() => expect(notices()).toHaveLength(1));
    const { payload } = notices()[0] as { payload: Record<string, unknown> };
    expect(payload).not.toHaveProperty("plugin");
    expect(String(payload.message).split("\n")[0]).toBe(`${focus} didn't build; its last build keeps running`);
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
  });

  it("shows nothing for the builds before the simulator is up, and a save's bundler errors with the rest", async () => {
    const fake = setup({ readOnly: join(focus, "dist") });
    const running = start(fake, [focus]);
    const child = await host(fake);
    ready(child);
    const notices = () => child.messages().filter((m) => m.type === "host.notice");
    expect(fake.err).toContain("notcho build: bun build failed");
    expect(notices()).toEqual([]);
    fake.watchers.get(focus)?.("src/index.tsx");
    fake.tick();
    await vi.waitFor(() => expect(notices()).toHaveLength(1));
    const lines = String((notices()[0] as { payload: Record<string, unknown> }).payload.message).split("\n");
    expect(lines.slice(1)).toEqual([`EACCES: permission denied, mkdir '${join(focus, "dist")}'`, "notcho build: bun build failed"]);
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
  });

  it("reports a load the core refused, and ignores lines it doesn't know", async () => {
    const fake = setup();
    const running = start(fake, [focus]);
    const child = await host(fake);
    child.write("not JSON");
    child.write(JSON.stringify({ v: 1, type: "plugin.log", payload: {} }));
    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(1));
    const payload = { code: "load-refused", message: "needs notcho ^9.0.0", requestId: "1" };
    child.write(JSON.stringify({ v: 1, type: "error", payload }));
    child.write(JSON.stringify({ v: 1, type: "error", payload: { code: "malformed", message: "bad line" } }));
    expect(fake.err).toEqual([
      `notcho dev: ${focus} didn't load: needs notcho ^9.0.0`,
      "notcho dev: the dev host refused a message: bad line",
    ]);
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
  });

  it("restarts a dev host that exits, on the same port and token, and loads the plugins again", async () => {
    const fake = setup();
    const running = start(fake, [focus]);
    const first = await host(fake);
    ready(first);
    await vi.waitFor(() => expect(loadsOf(first)).toHaveLength(1));
    first.exit(101);

    const second = await host(fake, 1);
    // The token goes in the environment: other users can read a command line in the process list.
    expect(second.call.args).toEqual(["--ui", ui, "--port", "5173"]);
    expect(second.call.env).toEqual({ NOTCHO_DEV_TOKEN: TOKEN });
    expect(first.call.env).toBeUndefined();
    expect(fake.err).toContain("notcho dev: the dev host stopped (exit code 101); restarting it");
    ready(second);
    await vi.waitFor(() => expect(loadsOf(second)).toHaveLength(1));
    expect(fake.out.filter((line) => line.includes("the simulator is at"))).toHaveLength(1);
    expect(fake.runs.filter((r) => r.command === "open")).toHaveLength(1);
    expect(await stop(fake, running, second)).toBe(EXIT.ok);
  });

  it("forgets the loads a stopped dev host never answered, and ignores answers to loads it didn't send", async () => {
    const fake = setup();
    const running = start(fake, [focus]);
    const first = await host(fake);
    ready(first);
    await vi.waitFor(() => expect(loadsOf(first)).toHaveLength(1));
    first.exit(101);
    const second = await host(fake, 1);
    const refused = (requestId: string) =>
      JSON.stringify({ v: 1, type: "error", payload: { code: "load-refused", message: "no", requestId } });
    second.write(refused("1"));
    second.write(JSON.stringify({ v: 1, type: "dev.load", id: "99", payload: null }));
    ready(second);
    await vi.waitFor(() => expect(loadsOf(second)).toHaveLength(1));
    second.write(refused("2"));
    second.write(refused("2"));
    ready(second);
    await vi.waitFor(() => expect(loadsOf(second)).toHaveLength(2));
    second.write(JSON.stringify({ v: 1, type: "dev.load", id: "3", payload: null }));
    second.write(refused("3"));
    expect(fake.err.slice(1)).toEqual([
      "notcho dev: the dev host refused a message: no",
      `notcho dev: ${focus} didn't load: no`,
      "notcho dev: the dev host refused a message: no",
      "notcho dev: the dev host refused a message: no",
    ]);
    expect(await stop(fake, running, second)).toBe(EXIT.ok);
  });

  it("gives up after the dev host stops three times in a row", async () => {
    const fake = setup();
    const running = start(fake, [focus]);
    for (let n = 0; n < 4; n++) (await host(fake, n)).exit(1);
    expect(await running).toBe(EXIT.failure);
    expect(fake.processes).toHaveLength(4);
    expect(fake.err.at(-1)).toBe("notcho dev: the dev host keeps stopping; giving up");
    expect(fake.watchers.size).toBe(0);
  });

  it("says how to get the dev host when it isn't found", async () => {
    const fake = setup();
    const running = start(fake, [focus]);
    (await host(fake)).exit(127);
    expect(await running).toBe(EXIT.failure);
    expect(fake.err).toEqual([
      "notcho dev: notcho-dev-host wasn't found: put it on the PATH or set NOTCHO_DEV_HOST to it (in a checkout of the notcho repository, build it with cargo build --release -p notcho-dev-host)",
    ]);
    expect(fake.processes).toHaveLength(1);
  });

  it("names NOTCHO_DEV_HOST when the program it names can't be run", async () => {
    const named = join("/", "no such", "notcho-dev-host");
    const fake = setup({ env: { NOTCHO_DEV_HOST: named } });
    const running = start(fake, [focus]);
    (await host(fake)).exit(127);
    expect(await running).toBe(EXIT.failure);
    expect(fake.err).toEqual([
      `notcho dev: NOTCHO_DEV_HOST is ${named}, which can't be run: fix the path (in a checkout of the notcho repository, build it with cargo build --release -p notcho-dev-host)`,
    ]);
  });

  it("stops watching and building on Ctrl-C", async () => {
    const fake = setup();
    const running = start(fake, [focus]);
    const child = await host(fake);
    ready(child);
    fake.watchers.get(focus)?.("src/index.tsx");
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
    expect(fake.watchers.size).toBe(0);
    expect(fake.timers.size).toBe(0);
  });

  it("leaves a manifest without a readable id to the build to report", async () => {
    for (const text of ["{ not json", JSON.stringify({ ...manifest("x"), id: 7 })]) {
      const fake = setup();
      fake.files.set(join(focus, "notcho.json"), text);
      fake.files.set(join(timer, "notcho.json"), text);
      const running = start(fake);
      const child = await host(fake);
      ready(child);
      expect(fake.out.join("\n")).toContain("notcho.json");
      expect(loadsOf(child)).toEqual([]);
      await stop(fake, running, child);
    }
  });

  it("loads a plugin rebuilt before the dev host is ready once it is", async () => {
    const fake = setup();
    const running = start(fake, [focus]);
    const child = await host(fake);
    fake.watchers.get(focus)?.("src/index.tsx");
    fake.tick();
    await vi.waitFor(() => expect(fake.runs.filter((r) => r.args[0] === "build")).toHaveLength(2));
    expect(loadsOf(child)).toEqual([]);
    ready(child);
    expect(loadsOf(child)).toHaveLength(1);
    await stop(fake, running, child);
  });

  it("doesn't load what finishes building after Ctrl-C", async () => {
    const fake = setup();
    const running = start(fake, [focus]);
    const child = await host(fake);
    ready(child);
    let release = () => {};
    const gate = new Promise<void>((resolve) => (release = resolve));
    const run = fake.ports.run;
    fake.ports.run = async (command, args, cwd) => {
      if (args[0] === "x") await gate;
      return run(command, args, cwd);
    };
    fake.watchers.get(focus)?.("src/index.tsx");
    fake.tick();
    const stopped = stop(fake, running, child);
    release();
    expect(await stopped).toBe(EXIT.ok);
    await vi.waitFor(() => expect(fake.runs.filter((r) => r.args[0] === "build")).toHaveLength(2));
    expect(loadsOf(child)).toHaveLength(1);
  });

  it("--app builds each plugin's payload once for the app and the dev host, so an image warning prints once (NOT-349 8)", async () => {
    const fake = setup({ env: { HOME: home }, focusFiles: { "assets/notes.txt": "x" } });
    fake.files.set(appFile, JSON.stringify({ port: 4321, token: TOKEN }));
    const running = start(fake, [focus], ["--app"]);
    const child = await host(fake);
    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(1));
    expect(appLoads(fake.sockets[0] as FakeSocket)[0]?.payload).toEqual(loadsOf(child)[0]?.payload);
    // A restarted dev host gets the same payload again, without reading the assets anew.
    child.exit(1);
    const restarted = await host(fake, 1);
    ready(restarted);
    await vi.waitFor(() => expect(loadsOf(restarted)).toHaveLength(1));
    const warning = "notcho dev: assets/notes.txt: not loaded: assets/ holds PNG, JPEG, GIF and WebP images only";
    expect(fake.err.filter((line) => line === warning)).toHaveLength(1);
    expect(await stop(fake, running, restarted)).toBe(EXIT.ok);
  });

  it("--app also streams each built plugin to notcho.app, again on save on the same session, and closes it on Ctrl-C", async () => {
    let broken = true;
    const fake = setup({ env: { HOME: home }, tsc: (project) => (project === timer && broken ? 2 : 0) });
    fake.files.set(appFile, JSON.stringify({ port: 4321, token: TOKEN }));
    const running = start(fake, [focus, timer], ["--app"]);
    const child = await host(fake);
    const socket = fake.sockets[0] as FakeSocket;
    expect(socket.url).toBe(`ws://127.0.0.1:4321/developer?token=${TOKEN}`);
    // The timer's build failed, so only the focus plugin goes, before the simulator is even ready.
    expect(appLoads(socket).map((m) => m.payload.bundle)).toEqual([`export default {}; // ${focus}`]);
    expect(fake.out).toContain("notcho dev: allow com.example.focus in notcho.app (Settings → Developer) to load it there");
    ready(child);
    await vi.waitFor(() => expect(loadsOf(child)).toHaveLength(1));
    expect(appLoads(socket)[0]?.payload).toEqual(loadsOf(child)[0]?.payload);
    socket.write(JSON.stringify({ v: 1, id: "1", type: "dev.load", payload: null }));
    expect(fake.out).toContain(`notcho dev: loaded com.example.focus into notcho.app from ${focus}`);

    broken = false;
    fake.watchers.get(timer)?.("src/index.tsx");
    fake.tick();
    await vi.waitFor(() => expect(appLoads(socket)).toHaveLength(2));
    expect(appLoads(socket)[1]?.payload.bundle).toBe(`export default {}; // ${timer}`);
    expect(loadsOf(child)).toHaveLength(2);
    expect(fake.sockets).toHaveLength(1);

    // The app going away leaves the simulator running.
    socket.end("disconnected");
    expect(fake.err).toContain("notcho dev: notcho.app closed the connection (disconnected); the simulator keeps running");
    expect(socket.closed).toBe(false);
    expect(await stop(fake, running, child)).toBe(EXIT.ok);
  });

  it("--app closes the app's session on Ctrl-C, and a host restart doesn't load into the app again", async () => {
    const fake = setup({ env: { HOME: home } });
    fake.files.set(appFile, JSON.stringify({ port: 4321, token: TOKEN }));
    const running = start(fake, [focus], ["--app"]);
    const first = await host(fake);
    const socket = fake.sockets[0] as FakeSocket;
    first.exit(101);
    ready(await host(fake, 1));
    expect(appLoads(socket)).toHaveLength(1);
    expect(await stop(fake, running, fake.processes[1] as FakeProcess)).toBe(EXIT.ok);
    expect(socket.closed).toBe(true);
  });

  it.each([
    [[focus], ["--standalone", "--app"], "--standalone and --app both load the plugins into an app: use one"],
    [[focus, timer], ["--standalone"], "--standalone runs one plugin in its own app: name one project, without --fixtures"],
    [[focus], ["--standalone", "--fixtures"], "--standalone runs one plugin in its own app: name one project, without --fixtures"],
  ])("--standalone refuses %j %j before building anything", async (projects, flags, message) => {
    const fake = setup();
    expect(await start(fake, projects, flags)).toBe(EXIT.usage);
    expect(fake.err).toEqual([`notcho dev: ${message}`]);
    expect(fake.runs).toEqual([]);
  });

  it("--standalone runs on macOS only, and fails before building anything elsewhere", async () => {
    const fake = setup({ platform: "linux" });
    expect(await start(fake, [focus], ["--standalone"])).toBe(EXIT.failure);
    expect(fake.err).toEqual(["notcho dev: --standalone runs the plugin in its macOS app, so it runs on macOS only"]);
    expect(fake.runs).toEqual([]);
    expect(fake.processes).toEqual([]);
  });

  it("--app fails before building anything when it can't reach notcho.app", async () => {
    for (const fake of [setup({ env: { HOME: home } }), setup({ env: { HOME: home }, platform: "linux" })]) {
      expect(await start(fake, [focus], ["--app"])).toBe(EXIT.failure);
      expect(fake.err).toHaveLength(1);
      expect(fake.runs).toEqual([]);
      expect(fake.processes).toEqual([]);
    }
  });
});
