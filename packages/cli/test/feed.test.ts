import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { EXIT } from "../src/cli.ts";
import { feedCommand } from "../src/feed.ts";
import { fakePorts } from "./fakes.ts";

const cwd = join("/", "Users", "me", "my plugin");
const NATIVE = join("/", "nm", "cli-darwin-arm64");
const NOTCHO = join(NATIVE, "bin", "notcho");
const URL = "https://example.com/focus/";

function world({ installed = true, exit = 0 } = {}) {
  return fakePorts({
    cwd,
    platform: "darwin",
    arch: "arm64",
    packages: { "@notcho/cli-darwin-arm64": NATIVE },
    files: installed ? { [NOTCHO]: "" } : {},
    exec: () => exit,
  });
}

const run = (fake: ReturnType<typeof world>, operands: string[]) =>
  feedCommand(fake.ports).run({ project: cwd, projects: [cwd], flags: new Set(), operands });

describe("notcho feed (ADR 0031)", () => {
  it("is described for --help and runs outside a plugin project", () => {
    const command = feedCommand(world().ports);
    expect(command.name).toBe("feed");
    expect(command.summary).toBe("write the signed update feed of a plugin's packages");
    expect(command.anywhere).toBe(true);
    expect(command.flags).toEqual({});
    expect(command.operands?.usage).toBe("<file> <url> <packages...>");
    expect(command.operands?.summary).toContain("serve the feed at notcho.json's updates URL");
  });

  it("has the native notcho write the feed, paths relative to the working directory", async () => {
    const fake = world();
    expect(await run(fake, ["feed.json", URL, "focus 1.0.0.notchoplugin", "focus-1.1.0.notchoplugin"])).toBe(EXIT.ok);
    expect(fake.execs).toEqual([
      {
        command: NOTCHO,
        args: ["feed", resolve(cwd, "feed.json"), URL, resolve(cwd, "focus 1.0.0.notchoplugin"), resolve(cwd, "focus-1.1.0.notchoplugin")],
        cwd,
      },
    ]);
  });

  it("fails when the native notcho does", async () => {
    expect(await run(world({ exit: 1 }), ["feed.json", URL, "a.notchoplugin"])).toBe(EXIT.failure);
  });

  it("says why when there is no native notcho, running nothing", async () => {
    const fake = world({ installed: false });
    expect(await run(fake, ["feed.json", URL, "a.notchoplugin"])).toBe(EXIT.failure);
    expect(fake.execs).toEqual([]);
    expect(fake.err[0]).toMatch(/^notcho feed: .* is missing/);
  });

  it.each([[[]], [["feed.json"]], [["feed.json", URL]]])("refuses %j as a usage error", async (operands) => {
    const fake = world();
    expect(await run(fake, operands)).toBe(EXIT.usage);
    expect(fake.err).toEqual([
      `notcho feed: expected <file> <url> <packages...>, not "${operands.join(" ")}".`,
      "Run notcho feed --help for its usage.",
    ]);
    expect(fake.execs).toEqual([]);
  });
});
