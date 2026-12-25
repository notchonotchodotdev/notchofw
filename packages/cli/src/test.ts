import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { TARGET_FLAGS, targetOf } from "./build.ts";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import type { Ports } from "./ports.ts";

const TITLE = "notcho test";
/** Registers @notcho/test's matchers with bun test's `expect`. */
export const PRELOAD = fileURLToPath(new URL("../preload.js", import.meta.url));
/** The file names bun test runs. */
const TEST_FILE = /(?:\.test|\.spec|_test_|_spec_)\.[jt]sx?$/;
/** Folders that hold no test of the plugin's: dependencies, build output and hidden ones. */
const SKIPPED = /^(?:node_modules|dist|\..*)$/;
const NOT_FOUND = 127;

/** `notcho test [filters...]`: bun test with @notcho/test preloaded (§17, §18). */
export function testCommand(ports: Ports): Command {
  return {
    name: "test",
    summary: "run the plugin's tests with bun test, @notcho/test's matchers preloaded",
    flags: TARGET_FLAGS,
    operands: { usage: "[filters...]", summary: "run only test files whose path contains one of these (as bun test takes them)" },
    async run(invocation) {
      const { project, operands } = invocation;
      if (!hasTests(project, ports)) {
        ports.err(
          `${TITLE}: no test files: bun test runs files named *.test.ts(x), *.spec.ts(x), *_test_.ts(x) or *_spec_.ts(x), e.g. src/index.test.tsx`,
        );
        return EXIT.failure;
      }
      // @notcho/test's render builds the plugins in the mode and flavor these name (§17).
      const { mode, flavor } = targetOf(invocation);
      const env = { ...(mode !== undefined && { NOTCHO_MODE: mode }), ...(flavor !== undefined && { NOTCHO_FLAVOR: flavor }) };
      const code = await ports.exec("bun", ["test", "--preload", PRELOAD, ...operands], project, env);
      if (code === NOT_FOUND) ports.err(`${TITLE}: Bun is needed to run tests: install it from https://bun.sh`);
      return code === EXIT.ok ? EXIT.ok : EXIT.failure;
    },
  };
}

function hasTests(dir: string, ports: Ports): boolean {
  return ports
    .list(dir)
    .some(({ name, kind }) => (kind === "directory" ? !SKIPPED.test(name) && hasTests(join(dir, name), ports) : TEST_FILE.test(name)));
}
