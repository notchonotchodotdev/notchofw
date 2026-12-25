import { SANDBOX_LIB, writeSandboxLib } from "./build.ts";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import type { Ports } from "./ports.ts";

const TITLE = "notcho types";

/** `notcho types`: the sandbox library `tsconfig.src.json` lists, which a new project's `postinstall` writes so it type-checks before its first build (§18). */
export function typesCommand(ports: Ports): Command {
  return {
    name: "types",
    summary: `write ${SANDBOX_LIB}, the sandbox's library the sources compile against (build writes it too)`,
    flags: {},
    async run({ project }) {
      if (!(await writeSandboxLib(project, ports))) {
        ports.err(`${TITLE}: TypeScript isn't installed in this project: add it to devDependencies and run bun install`);
        return EXIT.failure;
      }
      ports.out(`${TITLE}: wrote ${SANDBOX_LIB}`);
      return EXIT.ok;
    },
  };
}
