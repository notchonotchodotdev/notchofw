import { resolve } from "node:path";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import { nativeNotcho } from "./native.ts";
import type { Ports } from "./ports.ts";

/** `notcho feed`: writes a plugin's signed update feed from its packages (spec §13.6), through the native notcho. */
export function feedCommand(ports: Ports): Command {
  return {
    name: "feed",
    summary: "write the signed update feed of a plugin's packages",
    anywhere: true,
    flags: {},
    operands: {
      usage: "<file> <url> <packages...>",
      summary:
        "writes <file>, the feed listing each package (signed with your key, notcho keys) as served from the folder at <url>, signed with the same key; serve the feed at notcho.json's updates URL, and write it again before it expires: after 30 days, or NOTCHO_FEED_DAYS (1 to 365)",
    },
    async run({ project, operands }) {
      const [file, url, ...packages] = operands;
      if (file === undefined || url === undefined || packages.length === 0) {
        ports.err(`notcho feed: expected <file> <url> <packages...>, not "${operands.join(" ")}".`);
        ports.err("Run notcho feed --help for its usage.");
        return EXIT.usage;
      }
      const native = nativeNotcho(ports);
      if ("error" in native) {
        ports.err(`notcho feed: ${native.error}`);
        return EXIT.failure;
      }
      const path = (name: string) => resolve(ports.cwd, name);
      const args = ["feed", path(file), url, ...packages.map(path)];
      return (await ports.exec(native.path, args, project)) === EXIT.ok ? EXIT.ok : EXIT.failure;
    },
  };
}
