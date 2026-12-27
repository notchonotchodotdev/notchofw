import { resolve } from "node:path";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import { linkKey } from "./market.ts";
import { nativeNotcho } from "./native.ts";
import type { Ports } from "./ports.ts";

/** `notcho keys`: the developer's signing key in the OS keychain (ADR 0031), kept by the native notcho. */
export function keysCommand(ports: Ports): Command {
  return {
    name: "keys",
    summary: "make, show, rotate, revoke, export, import or link the key notcho pack signs packages with",
    anywhere: true,
    flags: {},
    operands: {
      usage: "new | show | rotate | revoke <feed>... | export <file> | import <file> | link <code>",
      summary:
        "new makes a key in the OS keychain; show prints its public key and fingerprint; rotate replaces it with a new key it signs over to, which every later package and feed carries; revoke adds its revocation to each update feed <feed>, to upload again; export writes it to <file>, encrypted with the passphrase in NOTCHO_SIGNING_PASSPHRASE, for a backup or for CI (NOTCHO_SIGNING_KEY); import stores such a backup in the OS keychain; link links it to the marketplace account notcho login signed in to, with <code> from your authenticator app",
    },
    async run({ project, operands }) {
      const [action, file, ...rest] = operands;
      const valid =
        action === "revoke"
          ? file !== undefined
          : rest.length === 0 &&
            (action === "export" || action === "import" || action === "link"
              ? file !== undefined
              : (action === "new" || action === "show" || action === "rotate") && file === undefined);
      if (!valid) {
        ports.err(
          `notcho keys: expected new, show, rotate, revoke <feed>..., export <file>, import <file> or link <code>, not "${operands.join(" ")}".`,
        );
        ports.err("Run notcho keys --help for its usage.");
        return EXIT.usage;
      }
      const native = nativeNotcho(ports);
      if ("error" in native) {
        ports.err(`notcho keys: ${native.error}`);
        return EXIT.failure;
      }
      if (action === "link") return linkKey(ports, native.path, file as string);
      const args = ["keys", ...operands.slice(0, 1), ...operands.slice(1).map((path) => resolve(ports.cwd, path))];
      return (await ports.exec(native.path, args, project)) === EXIT.ok ? EXIT.ok : EXIT.failure;
    },
  };
}
