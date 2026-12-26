import { join, resolve } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { type Command, EXIT, main } from "../src/cli.ts";
import { fakePorts } from "./fakes.ts";

// Absolute on every OS (with the drive on Windows), as a real working directory is.
const root = resolve("/", "work", "plugin");
const inProject = () => fakePorts({ cwd: root, files: { [join(root, "notcho.json")]: "{}" } });

function command(
  name: string,
  flags: Record<string, string> = {},
  operands?: Command["operands"],
): Command & { run: ReturnType<typeof vi.fn> } {
  return { name, summary: `${name} the plugin`, flags, ...(operands && { operands }), run: vi.fn(async () => 0) };
}

describe("notcho (spec §18)", () => {
  it("prints the commands and global options for --help, -h and no arguments", async () => {
    for (const argv of [["--help"], ["-h"], []]) {
      const { ports, out, err } = fakePorts();
      expect(await main(argv, [command("build"), command("validate")], ports)).toBe(EXIT.ok);
      expect(out).toEqual([
        "Usage: notcho <command> [options]",
        "",
        "Commands:",
        "  build     build the plugin",
        "  validate  validate the plugin",
        "",
        "Options:",
        "  -h, --help  show help",
        "  --version   show the version",
      ]);
      expect(err).toEqual([]);
    }
  });

  it("leaves hidden commands out of the help, but runs them and shows their own help", async () => {
    const hidden = { ...command("test-host"), hidden: true };
    const { ports, out } = inProject();
    expect(await main(["--help"], [command("build"), hidden], ports)).toBe(EXIT.ok);
    expect(out.filter((line) => line.includes("test-host"))).toEqual([]);
    expect(await main(["test-host", "--help"], [hidden], ports)).toBe(EXIT.ok);
    expect(out).toContain("Usage: notcho test-host [options]");
    expect(await main(["test-host"], [hidden], ports)).toBe(EXIT.ok);
    expect(hidden.run).toHaveBeenCalledOnce();
  });

  it("passes an option's value, written after it or after =, and shows it in the help", async () => {
    const dev = command("dev", { "--port <number>": "the port", "--app": "the app" });
    for (const argv of [
      ["dev", "--port", "4000", "--app"],
      ["dev", "--app", "--port=4000"],
    ]) {
      const { ports } = inProject();
      expect(await main(argv, [dev], ports)).toBe(EXIT.ok);
      expect(dev.run).toHaveBeenLastCalledWith({
        project: root,
        projects: [root],
        flags: new Set(["--app"]),
        operands: [],
        values: new Map([["--port", "4000"]]),
      });
    }
    const { ports, out } = fakePorts();
    await main(["dev", "--help"], [dev], ports);
    expect(out).toContain("  --port <number>  the port");
  });

  it("refuses an option without its value, and suggests an option by its name", async () => {
    const dev = command("dev", { "--port <number>": "the port" });
    for (const argv of [
      ["dev", "--port"],
      ["dev", "--port", "--port"],
      ["dev", "--port="],
    ]) {
      const { ports, err } = inProject();
      expect(await main(argv, [dev], ports)).toBe(EXIT.usage);
      expect(err).toEqual(["notcho dev: --port needs a value: --port <number>", "Run notcho dev --help for its usage."]);
    }
    const { ports, err } = inProject();
    expect(await main(["dev", "--prot", "1"], [dev], ports)).toBe(EXIT.usage);
    expect(err[0]).toBe('notcho dev: unknown option "--prot". Did you mean "--port"?');
    const flag = command("validate", { "--json": "JSON" });
    expect(await main(["validate", "--json=1"], [flag], inProject().ports)).toBe(EXIT.usage);
    expect(dev.run).not.toHaveBeenCalled();
  });

  it("prints its version", async () => {
    const { ports, out } = fakePorts({ version: "4.5.6" });
    expect(await main(["--version"], [], ports)).toBe(EXIT.ok);
    expect(out).toEqual(["notcho 4.5.6"]);
  });

  it("prints a command's help without needing a project", async () => {
    const validate = command("validate", { "--json": "print the report as JSON" });
    for (const argv of [
      ["validate", "--help"],
      ["validate", "--json", "-h"],
    ]) {
      const { ports, out } = fakePorts();
      expect(await main(argv, [validate], ports)).toBe(EXIT.ok);
      expect(out).toEqual([
        "Usage: notcho validate [options]",
        "",
        "validate the plugin",
        "",
        "Options:",
        "  --json      print the report as JSON",
        "  -h, --help  show help",
      ]);
    }
    expect(validate.run).not.toHaveBeenCalled();
  });

  it("runs a command in its project with its flags and returns its exit code", async () => {
    const { ports } = inProject();
    const validate = command("validate", { "--json": "JSON" });
    validate.run.mockResolvedValue(EXIT.failure);
    expect(await main(["validate", "--json"], [command("build"), validate], ports)).toBe(EXIT.failure);
    expect(validate.run).toHaveBeenCalledWith({ project: root, projects: [root], flags: new Set(["--json"]), operands: [] });
  });

  it("finds the project in a parent directory", async () => {
    const { ports } = fakePorts({ cwd: join(root, "src", "ui"), files: { [join(root, "notcho.json")]: "{}" } });
    const build = command("build");
    expect(await main(["build"], [build], ports)).toBe(EXIT.ok);
    expect(build.run).toHaveBeenCalledWith({ project: root, projects: [root], flags: new Set(), operands: [] });
  });

  it("explains a run outside a plugin project", async () => {
    const { ports, err } = fakePorts({ cwd: resolve("/", "home", "me") });
    const build = command("build");
    expect(await main(["build"], [build], ports)).toBe(EXIT.failure);
    expect(build.run).not.toHaveBeenCalled();
    expect(err.join("\n")).toContain(
      `not inside a notcho plugin project: no notcho.json in ${resolve("/", "home", "me")} or any folder above it`,
    );
    expect(err.join("\n")).toContain("bunx create-notcho-app");
  });

  it("runs a command that works anywhere in the working directory, project or not", async () => {
    const home = resolve("/", "home", "me");
    const { ports, err } = fakePorts({ cwd: home });
    const keys = { ...command("keys", {}, { usage: "<action>", summary: "what to do" }), anywhere: true };
    expect(await main(["keys", "show"], [keys], ports)).toBe(EXIT.ok);
    expect(keys.run).toHaveBeenCalledWith({ project: home, projects: [home], flags: new Set(), operands: ["show"] });
    expect(err).toEqual([]);
  });

  it("suggests the closest command for an unknown one", async () => {
    const { ports, err } = fakePorts();
    expect(await main(["biuld"], [command("build"), command("validate")], ports)).toBe(EXIT.usage);
    expect(err).toEqual(['notcho: unknown command "biuld". Did you mean "build"?', "Run notcho --help to see the commands."]);
  });

  it("does not suggest a command that is not close", async () => {
    const { ports, err } = fakePorts();
    expect(await main(["deploy"], [command("build"), command("validate")], ports)).toBe(EXIT.usage);
    expect(err).toEqual(['notcho: unknown command "deploy".', "Run notcho --help to see the commands."]);
  });

  it("refuses an unknown global flag", async () => {
    const { ports, err } = fakePorts();
    expect(await main(["--verbose"], [command("build")], ports)).toBe(EXIT.usage);
    expect(err).toEqual(['notcho: unknown option "--verbose".', "Run notcho --help to see the options."]);
  });

  it("refuses an unknown command flag, suggesting a close one", async () => {
    const validate = command("validate", { "--json": "JSON" });
    const { ports, err } = inProject();
    expect(await main(["validate", "--jsno"], [validate], ports)).toBe(EXIT.usage);
    expect(err).toEqual([
      'notcho validate: unknown option "--jsno". Did you mean "--json"?',
      "Run notcho validate --help to see the options.",
    ]);
    expect(validate.run).not.toHaveBeenCalled();
  });

  it("refuses an unexpected argument", async () => {
    const build = command("build");
    const { ports, err } = inProject();
    expect(await main(["build", "extra"], [build], ports)).toBe(EXIT.usage);
    expect(err).toEqual(['notcho build: unexpected argument "extra".', "Run notcho build --help for its usage."]);
    expect(build.run).not.toHaveBeenCalled();
  });

  it("passes operands to a command that takes them, flags anywhere, and everything after -- as operands", async () => {
    const { ports } = inProject();
    const test = command("test", { "--watch": "watch" }, { usage: "[filters...]", summary: "only test files matching these" });
    expect(await main(["test", "timer", "--watch", "--", "-t", "a name"], [test], ports)).toBe(EXIT.ok);
    expect(test.run).toHaveBeenCalledWith({
      project: root,
      projects: [root],
      flags: new Set(["--watch"]),
      operands: ["timer", "-t", "a name"],
    });
  });

  it("shows a command's operands in its help", async () => {
    const { ports, out } = fakePorts();
    const dev = command("dev", {}, { usage: "[paths...]", summary: "the plugin projects to load" });
    expect(await main(["dev", "--help"], [dev], ports)).toBe(EXIT.ok);
    expect(out).toEqual([
      "Usage: notcho dev [options] [paths...]",
      "",
      "dev the plugin",
      "",
      "Arguments:",
      "  [paths...]  the plugin projects to load",
      "",
      "Options:",
      "  -h, --help  show help",
    ]);
  });

  it("runs in each project given as an operand, from wherever it is started", async () => {
    const other = resolve("/", "work", "other plugin");
    const { ports } = fakePorts({
      cwd: resolve("/", "work"),
      files: { [join(root, "notcho.json")]: "{}", [join(other, "notcho.json")]: "{}", [join(other, "src", "index.ts")]: "" },
    });
    const dev = command("dev", {}, { usage: "[paths...]", summary: "projects", projects: true });
    expect(await main(["dev", "plugin", join(other, "src")], [dev], ports)).toBe(EXIT.ok);
    expect(dev.run).toHaveBeenCalledWith({
      project: root,
      projects: [root, other],
      flags: new Set(),
      operands: ["plugin", join(other, "src")],
    });
  });

  it("uses the project around the working directory when no project operand is given", async () => {
    const { ports } = inProject();
    const dev = command("dev", {}, { usage: "[paths...]", summary: "projects", projects: true });
    expect(await main(["dev"], [dev], ports)).toBe(EXIT.ok);
    expect(dev.run).toHaveBeenCalledWith({ project: root, projects: [root], flags: new Set(), operands: [] });
  });

  it("refuses a project operand that doesn't exist or isn't in a project", async () => {
    const dev = command("dev", {}, { usage: "[paths...]", summary: "projects", projects: true });
    const missing = fakePorts({ cwd: root, files: { [join(root, "notcho.json")]: "{}" } });
    expect(await main(["dev", "nowhere"], [dev], missing.ports)).toBe(EXIT.failure);
    expect(missing.err).toEqual([`notcho dev: ${join(root, "nowhere")} doesn't exist.`]);

    const outside = fakePorts({ cwd: resolve("/", "home"), files: { [resolve("/", "home", "notes", "a.txt")]: "" } });
    expect(await main(["dev", "notes"], [dev], outside.ports)).toBe(EXIT.failure);
    expect(outside.err.join("\n")).toContain(
      `not inside a notcho plugin project: no notcho.json in ${resolve("/", "home", "notes")} or any folder above it`,
    );
    expect(dev.run).not.toHaveBeenCalled();
  });
});
