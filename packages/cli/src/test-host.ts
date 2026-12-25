import { join } from "node:path";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import { nativeBinary } from "./native.ts";
import type { Ports } from "./ports.ts";

/** The other way to a test host, which a checkout of the repository (without the platform packages) needs. */
export const TEST_HOST_HINT =
  "Or set NOTCHO_TEST_HOST to a test host (in a checkout of the notcho repository, build it with cargo build --release -p notcho-test-host; it lands in target/release/).";

/**
 * The test host to run, as a command and its arguments, or what to do instead: the native notcho's
 * `test-host`, or in a checkout the standalone `notcho-test-host` built there, else only `NOTCHO_TEST_HOST` helps.
 */
export function nativeTestHost(ports: Ports): { path: string; args: string[] } | { error: string } {
  const native = nativeBinary(ports);
  if (!("error" in native)) return { path: native.path, args: ["test-host"] };
  const { error, checkout } = native;
  if (checkout === undefined) return { error: `${error}. ${TEST_HOST_HINT}` };
  const built = join(checkout, "target", "release", ports.platform === "win32" ? "notcho-test-host.exe" : "notcho-test-host");
  if (ports.exists(built)) return { path: built, args: [] };
  return {
    error: `set NOTCHO_TEST_HOST to a test host: this @notcho/cli comes from a checkout of the notcho repository, which has no prebuilt notcho. Build one with cargo build --release -p notcho-test-host in ${checkout}, then set NOTCHO_TEST_HOST=${built}`,
  };
}

/** `notcho test-host`: the native notcho's test host on the CLI's own stdio (§17, §18). */
export function testHostCommand(ports: Ports): Command {
  return {
    name: "test-host",
    summary: "serve the test host on stdio, as @notcho/test runs it",
    hidden: true,
    flags: {},
    async run({ project }) {
      const native = nativeTestHost(ports);
      if ("error" in native) {
        ports.err(`notcho test-host: ${native.error}`);
        return EXIT.failure;
      }
      return (await ports.exec(native.path, native.args, project)) === EXIT.ok ? EXIT.ok : EXIT.failure;
    },
  };
}
