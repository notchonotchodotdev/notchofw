import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { TARGET_FLAGS } from "../src/build.ts";
import { EXIT } from "../src/cli.ts";
import { PRELOAD, testCommand } from "../src/test.ts";
import { fakePorts } from "./fakes.ts";

const root = join("/", "Users", "me", "my plugin");

function project(files: string[], exit = 0) {
  return fakePorts({
    cwd: root,
    files: Object.fromEntries(["notcho.json", ...files].map((file) => [join(root, ...file.split("/")), ""])),
    exec: () => exit,
  });
}

const run = (fake: ReturnType<typeof project>, operands: string[] = [], values?: Map<string, string>) =>
  testCommand(fake.ports).run({ project: root, projects: [root], flags: new Set(), operands, ...(values && { values }) });

describe("notcho test (spec §17, §18)", () => {
  it("is described for --help", () => {
    const command = testCommand(project([]).ports);
    expect(command.name).toBe("test");
    expect(command.summary).toBe("run the plugin's tests with bun test, @notcho/test's matchers preloaded");
    expect(command.flags).toEqual(TARGET_FLAGS);
    expect(command.operands).toEqual({
      usage: "[filters...]",
      summary: "run only test files whose path contains one of these (as bun test takes them)",
    });
  });

  it("runs bun test in the project with @notcho/test preloaded, passing filters through", async () => {
    const fake = project(["src/index.test.tsx"]);
    expect(await run(fake, ["index", "-t", "a name"])).toBe(EXIT.ok);
    expect(fake.execs).toEqual([{ command: "bun", args: ["test", "--preload", PRELOAD, "index", "-t", "a name"], cwd: root }]);
    expect(PRELOAD).toMatch(/preload\.js$/);
  });

  it("passes --mode and --flavor to the tests, whose render builds the plugin so", async () => {
    const fake = project(["src/index.test.tsx"]);
    await run(
      fake,
      [],
      new Map([
        ["--mode", "staging"],
        ["--flavor", "beta"],
      ]),
    );
    await run(fake, [], new Map([["--flavor", "beta"]]));
    await run(fake, [], new Map([["--mode", "qa"]]));
    expect(fake.execs.map((call) => call.env)).toEqual([
      { NOTCHO_MODE: "staging", NOTCHO_FLAVOR: "beta" },
      { NOTCHO_FLAVOR: "beta" },
      { NOTCHO_MODE: "qa" },
    ]);
  });

  it("exits with bun's failure when a test fails", async () => {
    expect(await run(project(["src/index.test.tsx"], 1))).toBe(EXIT.failure);
  });

  it("says how to get Bun when it is missing", async () => {
    const fake = project(["src/index.test.tsx"], 127);
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.err).toEqual(["notcho test: Bun is needed to run tests: install it from https://bun.sh"]);
  });

  it("finds test files as bun test names them, outside dependencies, build output and hidden folders", async () => {
    for (const file of ["a.test.ts", "src/deep/b.spec.jsx", "c_test_.js", "src/d_spec_.tsx"]) {
      const fake = project([file]);
      expect(await run(fake)).toBe(EXIT.ok);
      expect(fake.execs).toHaveLength(1);
    }
  });

  it("says so when there are no test files, without running bun", async () => {
    const fake = project([
      "src/index.tsx",
      "src/test.ts",
      "node_modules/x/a.test.ts",
      "dist/b.test.js",
      ".cache/c.test.ts",
      "src/d.test.css",
    ]);
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.execs).toEqual([]);
    expect(fake.err).toEqual([
      "notcho test: no test files: bun test runs files named *.test.ts(x), *.spec.ts(x), *_test_.ts(x) or *_spec_.ts(x), e.g. src/index.test.tsx",
    ]);
  });
});
