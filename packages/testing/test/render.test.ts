import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { publicDefines } from "../src/environment.ts";
import type { Ports } from "../src/ports.ts";
import { render } from "../src/render.ts";
import { answerAll, CLI, FakeProcess, fakePorts } from "./fakes.ts";

const manifest = (id: string, permissions: string[] = []) =>
  JSON.stringify({
    schemaVersion: 1,
    id,
    name: "P",
    version: "1.0.0",
    category: "widget",
    presentation: "on-demand",
    engines: { notcho: "^1.0.0" },
    permissions,
  });

const project = "/work/my plugin";
const other = "/work/other plugin";
const files = {
  [join(project, "notcho.json")]: manifest("dev.example.one", ["storage"]),
  [join(project, "src", "index.tsx")]: "",
  [join(other, "notcho.json")]: manifest("dev.example.two"),
  [join(other, "src", "index.ts")]: "",
};

const types = (host: FakeProcess) => host.sent.map((m) => m.type);

describe("render", () => {
  it("builds the plugin, starts the test host and loads it", async () => {
    const host = new FakeProcess();
    const { ports, runs, spawned } = fakePorts(files, host);
    const resolve = vi.spyOn(ports, "resolvePackage");
    const rendered = await render(project, {}, ports);
    expect(resolve).toHaveBeenCalledWith("@notcho/cli", project);
    expect(runs).toEqual([
      {
        command: "bun",
        args: ["build", join(project, "src", "index.tsx"), "--target", "browser", "--format", "esm", ...publicDefines("development", {})],
        cwd: project,
      },
    ]);
    expect(spawned).toEqual([{ command: "/opt/bun dir/bun", args: [join(CLI, "src", "bin.ts"), "test-host"] }]);
    expect(types(host)).toEqual(["hello", "test.grant", "dev.load"]);
    expect(host.sent[0]?.payload).toEqual({ versions: [1] });
    expect(host.sent[1]?.payload).toEqual({ plugin: "dev.example.one", permissions: ["storage"] });
    expect(host.sent[2]?.payload).toEqual({
      manifest: JSON.parse(files[join(project, "notcho.json")] as string),
      bundle: `// bundle of ${join(project, "src", "index.tsx")}`,
    });
    expect(rendered.plugins).toEqual(["dev.example.one"]);
    await rendered.unmount();
    expect(host.closed).toBe(true);
  });

  it("builds in the development mode, inlining its NOTCHO_PUBLIC_ variables, unless options or notcho test say another", async () => {
    const env = { [join(project, ".env.development")]: "NOTCHO_PUBLIC_A=dev", [join(project, ".env.qa")]: "NOTCHO_PUBLIC_A=qa" };
    const defines = async (options: { mode?: string }, mode?: string) => {
      const { ports, runs } = fakePorts({ ...files, ...env }, new FakeProcess(answerAll));
      if (mode !== undefined) ports.env.NOTCHO_MODE = mode;
      await (await render(project, options, ports)).unmount();
      return runs[0]?.args.slice(6);
    };
    expect(await defines({})).toEqual(publicDefines("development", { NOTCHO_PUBLIC_A: "dev" }));
    expect(await defines({ mode: "qa" })).toEqual(publicDefines("qa", { NOTCHO_PUBLIC_A: "qa" }));
    expect(await defines({}, "qa")).toEqual(publicDefines("qa", { NOTCHO_PUBLIC_A: "qa" }));
    expect(await defines({ mode: "development" }, "qa")).toEqual(publicDefines("development", { NOTCHO_PUBLIC_A: "dev" }));
  });

  it("builds a flavor's manifest, which grants and loads under its own id", async () => {
    const config = { flavors: { staging: { idSuffix: ".staging", name: "Staging" } } };
    const run: Ports["run"] = async (_, args) =>
      args[0] === "--print" ? { code: 0, stdout: JSON.stringify(config), stderr: "" } : { code: 0, stdout: "// bundle", stderr: "" };
    for (const [options, env] of [
      [{ flavor: "staging" }, undefined],
      [{}, "staging"],
    ] as const) {
      const host = new FakeProcess(answerAll);
      const { ports } = fakePorts({ ...files, [join(project, "notcho.config.ts")]: "" }, host, run);
      if (env !== undefined) ports.env.NOTCHO_FLAVOR = env;
      const rendered = await render(project, options, ports);
      expect(rendered.plugins).toEqual(["dev.example.one.staging"]);
      expect(host.sent[1]?.payload).toEqual({ plugin: "dev.example.one.staging", permissions: ["storage"] });
      expect(host.sent[2]?.payload).toMatchObject({ manifest: { id: "dev.example.one.staging", name: "Staging" } });
      await rendered.unmount();
    }
  });

  it("refuses a flavor or mode it can't build, before any host starts", async () => {
    const { ports, spawned } = fakePorts(files, new FakeProcess());
    await expect(render(project, { flavor: "staging" }, ports)).rejects.toThrow(
      `Building ${project} failed:\n--flavor staging needs notcho.config.ts in ${project}, with a staging flavor`,
    );
    await expect(render(project, { mode: "Prod" }, ports)).rejects.toThrow('--mode: "Prod" can\'t name a mode');
    expect(spawned).toEqual([]);
  });

  it("runs the test host NOTCHO_TEST_HOST names", async () => {
    const host = new FakeProcess();
    const { ports, spawned } = fakePorts(files, host);
    ports.env.NOTCHO_TEST_HOST = "/opt/my tools/notcho-test-host";
    await render(project, {}, ports);
    expect(spawned[0]?.command).toBe("/opt/my tools/notcho-test-host");
  });

  it("says to install @notcho/cli when the project can't find it, before building anything", async () => {
    const { ports, runs, spawned } = fakePorts(files, new FakeProcess());
    ports.resolvePackage = () => undefined;
    await expect(render(project, {}, ports)).rejects.toThrow(
      "@notcho/cli isn't installed in /work/my plugin: add it to devDependencies (it runs the test host), or set NOTCHO_TEST_HOST to a test host.",
    );
    expect(runs).toEqual([]);
    expect(spawned).toEqual([]);
  });

  it("says when the installed @notcho/cli has no notcho command", async () => {
    const { ports, spawned } = fakePorts({ ...files, [join(CLI, "package.json")]: "{}" }, new FakeProcess());
    await expect(render(project, {}, ports)).rejects.toThrow(`${join(CLI, "package.json")} has no notcho command: reinstall @notcho/cli.`);
    expect(spawned).toEqual([]);
  });

  it("says the same when the installed @notcho/cli has no package.json", async () => {
    const { ports } = fakePorts(files, new FakeProcess());
    ports.resolvePackage = () => "/work/broken cli";
    await expect(render(project, {}, ports)).rejects.toThrow(`${join("/work/broken cli", "package.json")} has no notcho command`);
  });

  it("loads several plugins in order", async () => {
    const host = new FakeProcess();
    const { ports } = fakePorts(files, host);
    const rendered = await render([project, other], {}, ports);
    expect(types(host)).toEqual(["hello", "test.grant", "dev.load", "test.grant", "dev.load"]);
    expect(host.sent[3]?.payload).toEqual({ plugin: "dev.example.two", permissions: [] });
    expect(rendered.plugins).toEqual(["dev.example.one", "dev.example.two"]);
  });

  it("puts plugins on the display given", async () => {
    const host = new FakeProcess();
    const { ports } = fakePorts(files, host);
    const display = {
      id: "ext",
      bounds: { x: 0, y: 0, width: 1920, height: 1080 },
      scale: 1,
      notch: null,
      menuBarHeight: 24,
      isBuiltin: false,
    };
    await render(project, { display }, ports);
    expect(host.sent[1]).toMatchObject({ type: "test.setDisplays", payload: { displays: [display] } });
  });

  it("sets the wall clock before the plugins load, so onLoad reads it", async () => {
    const host = new FakeProcess();
    const { ports } = fakePorts(files, host);
    await render(project, { clock: new Date("2026-12-23T09:30:00Z") }, ports);
    expect(types(host)).toEqual(["hello", "test.setClock", "test.grant", "dev.load"]);
    expect(host.sent[1]?.payload).toEqual({ wall: Date.UTC(2026, 11, 23, 9, 30) });
  });

  it("sets the OS plugins run as before they load, and leaves the test host's macOS by default", async () => {
    const host = new FakeProcess();
    const { ports } = fakePorts(files, host);
    await render(project, { platform: "linux" }, ports);
    expect(types(host)).toEqual(["hello", "test.setPlatform", "test.grant", "dev.load"]);
    expect(host.sent[1]?.payload).toEqual({ platform: "linux" });
    const fixed = new FakeProcess();
    await render(project, {}, fakePorts(files, fixed).ports);
    expect(types(fixed)).toEqual(["hello", "test.grant", "dev.load"]);
  });

  it("loads a plugin with its message catalogs, leaving out other files in locales/", async () => {
    const host = new FakeProcess();
    const locales = join(project, "locales");
    const withCatalogs = {
      ...files,
      [join(locales, "en.json")]: '{"hi":"Hi"}',
      [join(locales, "pt-BR.json")]: '{"hi":"Oi"}',
      [join(locales, "notes.md")]: "",
    };
    await render(project, {}, fakePorts(withCatalogs, host).ports);
    const { assets } = (host.sent[2] as { payload: { assets: unknown } }).payload;
    expect(assets).toEqual({
      "locales/en.json": Buffer.from('{"hi":"Hi"}').toString("base64"),
      "locales/pt-BR.json": Buffer.from('{"hi":"Oi"}').toString("base64"),
    });
  });

  it("sets the user's preferences before the plugins load and later, leaving the test host's fixed ones by default", async () => {
    const host = new FakeProcess();
    const r = await render(project, { preferences: { languages: ["ar"], layoutDirection: "rtl" } }, fakePorts(files, host).ports);
    await r.setPreferences({ colorScheme: "dark" });
    expect(types(host)).toEqual(["hello", "test.setPreferences", "test.grant", "dev.load", "test.setPreferences"]);
    expect(host.sent[1]?.payload).toEqual({ languages: ["ar"], layoutDirection: "rtl" });
    expect(host.sent[4]?.payload).toEqual({ colorScheme: "dark" });
    const fixed = new FakeProcess();
    await render(project, {}, fakePorts(files, fixed).ports);
    expect(types(fixed)).toEqual(["hello", "test.grant", "dev.load"]);
  });

  it("refuses a start time that isn't a valid Date, and stops the host", async () => {
    const host = new FakeProcess();
    const { ports } = fakePorts(files, host);
    await expect(render(project, { clock: new Date(Number.NaN) }, ports)).rejects.toThrow("clock takes a valid Date, not Invalid Date");
    expect(host.closed).toBe(true);
  });

  it("grants what the options name instead of what the manifest declares", async () => {
    const host = new FakeProcess();
    const { ports } = fakePorts(files, host);
    await render([project, other], { permissions: { "dev.example.one": [] } }, ports);
    expect(host.sent[1]?.payload).toEqual({ plugin: "dev.example.one", permissions: [] });
    expect(host.sent[3]?.payload).toEqual({ plugin: "dev.example.two", permissions: [] });
  });

  it("grants nothing to a plugin whose manifest declares nothing", async () => {
    const host = new FakeProcess();
    const bare = JSON.stringify({ ...JSON.parse(manifest("dev.example.one")), permissions: undefined });
    const { ports } = fakePorts({ ...files, [join(project, "notcho.json")]: bare }, host);
    await render(project, {}, ports);
    expect(host.sent[1]?.payload).toEqual({ plugin: "dev.example.one", permissions: [] });
  });

  it("shows a build error with bun's source location and starts no host", async () => {
    const host = new FakeProcess();
    const failed = { code: 1, stdout: "", stderr: `error: Unexpected ;\n    at ${project}/src/index.tsx:1:11\n` };
    const { ports, spawned } = fakePorts(files, host, () => Promise.resolve(failed));
    await expect(render(project, {}, ports)).rejects.toThrow(
      `Building ${project} failed:\nerror: Unexpected ;\n    at ${project}/src/index.tsx:1:11`,
    );
    expect(spawned).toEqual([]);
  });

  it("falls back to stdout when a failed build printed nothing on stderr", async () => {
    const { ports } = fakePorts(files, new FakeProcess(), () => Promise.resolve({ code: 1, stdout: "bad\n", stderr: "" }));
    await expect(render(project, {}, ports)).rejects.toThrow("failed:\nbad");
  });

  it("refuses a folder without a notcho.json", async () => {
    const { ports } = fakePorts({}, new FakeProcess());
    await expect(render("/nowhere", {}, ports)).rejects.toThrow(`No notcho.json in /nowhere`);
  });

  it("refuses a notcho.json that isn't JSON", async () => {
    const { ports } = fakePorts({ [join(project, "notcho.json")]: "{" }, new FakeProcess());
    await expect(render(project, {}, ports)).rejects.toThrow(`${join(project, "notcho.json")} is not valid JSON`);
  });

  it("refuses a project without an entry point", async () => {
    const { ports } = fakePorts({ [join(project, "notcho.json")]: manifest("dev.example.one") }, new FakeProcess());
    await expect(render(project, {}, ports)).rejects.toThrow("no entry point: src/index.tsx, src/index.ts, src/index.jsx or src/index.js");
  });

  it("fails with the plugin's error when its load fails, and stops the host", async () => {
    const host = new FakeProcess((message, h) => {
      if (message.type !== "dev.load") return answerAll(message, h);
      h.write({ v: 1, type: "plugin.error", payload: { plugin: "dev.example.one", message: "Error: boom" } });
      h.write({ v: 1, type: "error", payload: { code: "load-failed", message: "Error: boom", requestId: message.id } });
    });
    const { ports } = fakePorts(files, host);
    await expect(render(project, {}, ports)).rejects.toThrow("dev.example.one failed to load: load-failed: Error: boom");
    expect(host.closed).toBe(true);
  });

  it("keeps what the plugins render, alert, report and log", async () => {
    const frame = { seq: 1, plugin: "dev.example.one", revision: 1, slots: { expanded: null } };
    const host = new FakeProcess((message, h) => {
      if (message.type === "dev.load") {
        h.write({ v: 1, type: "render.frame", payload: frame });
        h.write({ v: 1, type: "plugin.log", payload: { plugin: "dev.example.one", level: "warn", message: "w" } });
        h.write({ v: 1, type: "plugin.error", payload: { plugin: "dev.example.one", message: "e" } });
        h.write({ v: 1, type: "test.alert", payload: { plugin: "dev.example.one", duration: null } });
      }
      answerAll(message, h);
    });
    const { ports } = fakePorts(files, host);
    const rendered = await render(project, {}, ports);
    expect(rendered.frames).toEqual([frame]);
    expect(rendered.alerts).toEqual([{ plugin: "dev.example.one", duration: null }]);
    expect(rendered.logs).toEqual([{ plugin: "dev.example.one", level: "warn", message: "w" }]);
    expect(rendered.errors).toEqual([{ plugin: "dev.example.one", message: "e" }]);
  });

  it("surfaces the accessibility warnings of the current trees", async () => {
    const iconOnly = { type: "Button", props: { icon: "play" } };
    const host = new FakeProcess((message, h) => {
      if (message.type === "dev.load") {
        h.write({ v: 1, type: "render.frame", payload: { seq: 1, plugin: "dev.example.one", revision: 1, slots: { expanded: iconOnly } } });
      }
      answerAll(message, h);
    });
    const rendered = await render(project, {}, fakePorts(files, host).ports);
    expect(rendered.accessibilityWarnings).toEqual([
      "expanded > Button[0] (dev.example.one): a Button with no label needs an accessibilityLabel for VoiceOver to read.",
    ]);
  });
});
