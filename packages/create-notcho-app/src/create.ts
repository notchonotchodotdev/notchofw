import { basename, join, relative, resolve } from "node:path";
import { WINDOWS_DEVICE_NAMES } from "../../../crates/notcho-protocol/generated/ts/protocol.ts";
import type { Ports } from "./ports.ts";
import { TEMPLATES, type TemplateName } from "./templates.ts";

const TITLE = "create-notcho-app";
/** Exit codes, as the notcho command's: 0 success, 1 failed, 2 a wrong command line. */
export const EXIT = { ok: 0, failure: 1, usage: 2 } as const;
const NAMES = Object.keys(TEMPLATES) as TemplateName[];
const USAGE = `Usage: ${TITLE} <name> [--template ${NAMES.join("|")}]`;
/** A name that is a valid npm package name and, after `com.example.`, a manifest id segment (§12.2) of 40 characters at most (the manifest's `name` limit). */
const NAME = /^(?=.{1,40}$)[a-z0-9]+(?:-[a-z0-9]+)*$/;
// Pinned, as the repository pins them: the Biome whose rules biome.json names and the TypeScript the sandbox lib is tested with.
const BIOME = "2.6.11";
const TYPESCRIPT = "7.1.2";

/** Runs `create-notcho-app` and returns its exit code. */
export async function create(argv: readonly string[], ports: Ports): Promise<number> {
  if (argv.some((arg) => arg === "--help" || arg === "-h")) {
    ports.out(USAGE);
    ports.out("");
    ports.out("Creates a Notcho plugin project in the folder <name>. Templates:");
    ports.out("  minimal         a plugin that says hello (the default)");
    ports.out("  timer           a countdown with Start, Pause and Reset");
    ports.out("  network-widget  a widget that fetches from a server");
    return EXIT.ok;
  }
  const args = parse(argv);
  if ("error" in args) {
    ports.err(`${TITLE}: ${args.error}`);
    if (args.usage) ports.err(USAGE);
    return EXIT.usage;
  }
  const name = basename(args.path);
  if (!NAME.test(name)) {
    ports.err(
      `${TITLE}: "${name}" can't name a plugin: use 1 to 40 lowercase letters, digits and single dashes, starting and ending with a letter or digit, e.g. my-plugin.`,
    );
    return EXIT.usage;
  }
  if (WINDOWS_DEVICE_NAMES.includes(name)) {
    ports.err(`${TITLE}: "${name}" can't name a plugin: Windows reserves it for a device; pick another, e.g. my-plugin.`);
    return EXIT.usage;
  }
  const folder = resolve(ports.cwd, args.path);
  if ((ports.entries(folder)?.length ?? 0) > 0) {
    ports.err(`${TITLE}: ${folder} already exists and isn't empty; pick another name or empty it.`);
    return EXIT.failure;
  }

  const id = `com.example.${name}`;
  const title = displayName(name);
  for (const [path, text] of Object.entries(files(name, id, title, args.template, ports.version))) {
    ports.writeText(join(folder, ...path.split("/")), text);
  }
  ports.mkdir(join(folder, "assets"));
  ports.out(`${TITLE}: created ${title} (${id}) from the ${args.template} template in ${folder}`);
  const where = relative(ports.cwd, folder);
  for (const line of ["Next:", `  cd ${where.includes(" ") ? `"${where}"` : where}`, "  bun install", "  bun run dev"]) ports.out(line);
  return EXIT.ok;
}

type Args = { path: string; template: TemplateName } | { error: string; usage?: true };

function parse(argv: readonly string[]): Args {
  let path: string | undefined;
  let template: string = "minimal";
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i] as string;
    if (arg === "--template") {
      const value = argv[++i];
      if (value === undefined) return { error: "--template needs a template name.", usage: true };
      template = value;
    } else if (arg.startsWith("-")) return { error: `unknown option "${arg}".`, usage: true };
    else if (path === undefined) path = arg;
    else return { error: `unexpected argument "${arg}".`, usage: true };
  }
  if (path === undefined) return { error: `name the plugin: ${TITLE} my-plugin`, usage: true };
  if (!Object.hasOwn(TEMPLATES, template)) {
    const list = `${NAMES.slice(0, -1).join(", ")} and ${NAMES.at(-1)}`;
    return { error: `unknown template "${template}"; the templates are ${list}.` };
  }
  return { path, template: template as TemplateName };
}

/** `my-plugin` → `My Plugin`. */
export function displayName(name: string): string {
  return name
    .split("-")
    .map((word) => word.charAt(0).toUpperCase() + word.slice(1))
    .join(" ");
}

/** JSON as Biome formats it (so the project passes its own lint): objects one member a line, arrays on one line. */
const json = (value: Json) => `${formatJson(value, "")}\n`;

type Json = string | number | boolean | readonly Json[] | { readonly [key: string]: Json };

function formatJson(value: Json, indent: string): string {
  if (Array.isArray(value)) return `[${value.map((item) => formatJson(item, indent)).join(", ")}]`;
  if (typeof value !== "object") return JSON.stringify(value);
  const inner = `${indent}  `;
  const members = Object.entries(value).map(([key, member]) => `${inner}${JSON.stringify(key)}: ${formatJson(member, inner)}`);
  return `{\n${members.join(",\n")}\n${indent}}`;
}

/** Every file of the project, by project-relative path. */
function files(name: string, id: string, title: string, template: TemplateName, version: string): Record<string, string> {
  const { manifest, files: sources } = TEMPLATES[template];
  return {
    "notcho.json": json({
      $schema: "https://notchonotcho.dev/schema/manifest-v1.json",
      schemaVersion: 1,
      id,
      name: title,
      version: "0.1.0",
      description: "A Notcho plugin",
      category: "widget",
      presentation: "on-demand",
      engines: { notcho: "^1.0.0" },
      ...manifest,
    }),
    "package.json": json({
      name,
      version: "0.1.0",
      private: true,
      type: "module",
      scripts: { dev: "notcho dev", build: "notcho build", test: "notcho test", pack: "notcho pack", lint: "biome check ." },
      dependencies: { "@notcho/sdk": version },
      devDependencies: { "@biomejs/biome": BIOME, "@notcho/cli": version, "@notcho/test": version, typescript: TYPESCRIPT },
    }),
    // The sandbox has only ES2023 and the globals of §11.6, so plugins compile against exactly those (`notcho build`
    // writes .notcho/es2023.d.ts from the project's TypeScript). Tests run in Bun, so they aren't compiled with them.
    "tsconfig.json": json({
      compilerOptions: {
        target: "ES2023",
        module: "ESNext",
        moduleResolution: "bundler",
        strict: true,
        noEmit: true,
        allowImportingTsExtensions: true,
        noLib: true,
        types: [],
        jsx: "react-jsx",
        jsxImportSource: "@notcho/sdk",
      },
      files: [".notcho/es2023.d.ts", "node_modules/@notcho/sdk/sandbox.d.ts"],
      include: ["src"],
      exclude: ["src/**/*.test.tsx"],
    }),
    "biome.json": json({
      $schema: `https://biomejs.dev/schemas/${BIOME}/schema.json`,
      files: { includes: ["**", "!**/node_modules", "!dist", "!.notcho"] },
      formatter: { indentStyle: "space", lineWidth: 120 },
      linter: {
        rules: {
          preset: "recommended",
          correctness: { useHookAtTopLevel: "error", useExhaustiveDependencies: "error" },
        },
      },
    }),
    ".gitignore": "node_modules/\ndist/\n.notcho/\n*.notchoplugin\n",
    "README.md": `# ${title}

A [Notcho](https://notchonotcho.dev) plugin.

- \`bun run dev\` runs it in the simulator and reloads it when you save.
- \`bun run test\` runs \`src/index.test.tsx\` against the real core.
- \`bun run build\` type-checks, bundles and validates it; \`bun run pack\` makes \`${id}-0.1.0.notchoplugin\`.

Its id, \`${id}\`, is in \`notcho.json\`: change \`com.example\` to a domain of yours before you publish it.
`,
    ...sources,
  };
}
