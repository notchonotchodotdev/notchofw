import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import { nativeBinary } from "./native.ts";
import type { Ports } from "./ports.ts";

/** `notcho test-host`: the native notcho's test host on the CLI's own stdio (§17, §18). */
export function testHostCommand(ports: Ports): Command {
  return {
    name: "test-host",
    summary: "serve the test host on stdio, as @notcho/test runs it",
    flags: {},
    async run({ project }) {
      const native = nativeBinary(ports);
      if ("error" in native) {
        ports.err(`notcho test-host: ${native.error}`);
        return EXIT.failure;
      }
      return (await ports.exec(native.path, ["test-host"], project)) === EXIT.ok ? EXIT.ok : EXIT.failure;
    },
  };
}
