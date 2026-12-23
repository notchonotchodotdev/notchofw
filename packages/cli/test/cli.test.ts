import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { type Command, EXIT, main } from "../src/cli.ts";
import { fakePorts } from "./fakes.ts";

const root = join("/", "work", "plugin");
const inProject = () => fakePorts({ cwd: root, files: { [join(root, "notcho.json")]: "{}" } });

function command(name: string, flags: Record<string, string> = {}): Command & { run: ReturnType<typeof vi.fn> } {
  return { name, summary: `${name} the plugin`, flags, run: vi.fn(async () => 0) };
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
    expect(validate.run).toHaveBeenCalledWith({ project: root, flags: new Set(["--json"]) });
  });

  it("finds the project in a parent directory", async () => {
    const { ports } = fakePorts({ cwd: join(root, "src", "ui"), files: { [join(root, "notcho.json")]: "{}" } });
    const build = command("build");
    expect(await main(["build"], [build], ports)).toBe(EXIT.ok);
    expect(build.run).toHaveBeenCalledWith({ project: root, flags: new Set() });
  });

  it("explains a run outside a plugin project", async () => {
    const { ports, err } = fakePorts({ cwd: join("/", "home", "me") });
    const build = command("build");
    expect(await main(["build"], [build], ports)).toBe(EXIT.failure);
    expect(build.run).not.toHaveBeenCalled();
    expect(err.join("\n")).toContain(
      `not inside a Notcho plugin project: no notcho.json in ${join("/", "home", "me")} or any folder above it`,
    );
    expect(err.join("\n")).toContain("bunx create-notcho-app");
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
});
