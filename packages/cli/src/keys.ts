import { resolve } from "node:path";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import { nativeNotcho } from "./native.ts";
import type { Ports } from "./ports.ts";

/** `notcho keys`: the developer's signing key in the OS keychain (ADR 0031), kept by the native notcho. */
export function keysCommand(ports: Ports): Command {
  return {
    name: "keys",
    summary: "make, show or export the key notcho pack signs packages with",
    anywhere: true,
    flags: {},
    operands: {
      usage: "new | show | export <file>",
      summary:
        "new makes a key in the OS keychain; show prints its public key and fingerprint; export writes it to <file>, encrypted with the passphrase in NOTCHO_SIGNING_PASSPHRASE, for a backup or for CI (NOTCHO_SIGNING_KEY)",
    },
    async run({ project, operands }) {
      const [action, file, ...rest] = operands;
      const valid =
        rest.length === 0 && (action === "export" ? file !== undefined : (action === "new" || action === "show") && file === undefined);
      if (!valid) {
        ports.err(`notcho keys: expected new, show or export <file>, not "${operands.join(" ")}".`);
        ports.err("Run notcho keys --help for its usage.");
        return EXIT.usage;
      }
      const native = nativeNotcho(ports);
      if ("error" in native) {
        ports.err(`notcho keys: ${native.error}`);
        return EXIT.failure;
      }
      const args = ["keys", ...operands.slice(0, 1), ...operands.slice(1).map((path) => resolve(ports.cwd, path))];
      return (await ports.exec(native.path, args, project)) === EXIT.ok ? EXIT.ok : EXIT.failure;
    },
  };
}
