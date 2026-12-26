import { basename, join, relative, resolve, sep } from "node:path";
import { WINDOWS_DEVICE_NAMES } from "./generated/protocol.ts";
import { placeholderIcon } from "./icon.ts";
import type { Ports } from "./ports.ts";
import { TEMPLATES, type TemplateName } from "./templates.ts";

const TITLE = "create-notcho-app";
/** Exit codes, as the notcho command's: 0 success, 1 failed, 2 a wrong command line. */
export const EXIT = { ok: 0, failure: 1, usage: 2 } as const;
const NAMES = Object.keys(TEMPLATES) as TemplateName[];
const USAGE = `Usage: ${TITLE} <name> [--template ${NAMES.join("|")}] [--standalone] [--local <repo>]`;
/** A name that is a valid npm package name and, after `com.example.`, a manifest id segment (§12.2) of 40 characters at most (the manifest's `name` limit). */
const NAME = /^(?=.{1,40}$)[a-z0-9]+(?:-[a-z0-9]+)*$/;
// Pinned, as the repository pins them: the Biome whose rules biome.json names and the TypeScript the sandbox lib is tested with.
const BIOME = "2.6.12";
const TYPESCRIPT = "7.1.2";
const BUN_TYPES = "1.5.0";

/** Runs `create-notcho-app` and returns its exit code. */
export async function create(argv: readonly string[], ports: Ports): Promise<number> {
  if (argv.some((arg) => arg === "--help" || arg === "-h")) {
    ports.out(USAGE);
    ports.out("");
    ports.out("Creates a notcho plugin project in the folder <name>. Templates:");
    ports.out("  minimal         a plugin that says hello (the default)");
    ports.out("  timer           a countdown with Start, Pause and Reset");
    ports.out("  network-widget  a widget that fetches from a server");
    ports.out("");
    ports.out("--standalone also makes it a standalone Mac app of its own: an app section, an icon to replace, and scripts");
    ports.out("to develop, build, sign and notarize it.");
    ports.out("--local <repo> takes @notcho/sdk, @notcho/ui, @notcho/cli and @notcho/test from a checkout of the notcho repository");
    ports.out("(one you have run `bun install` in) instead of npm.");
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

  const repo = args.local === undefined ? undefined : resolve(ports.cwd, args.local);
  const packages = repo === undefined ? undefined : join(repo, "packages");
  if (packages !== undefined && !LOCAL_PACKAGES.every((folder) => ports.entries(packages)?.includes(folder))) {
    ports.err(
      `${TITLE}: ${repo} isn't a checkout of the notcho repository: it needs packages/sdk, packages/cli, packages/testing and packages/ui.`,
    );
    return EXIT.failure;
  }
  // `link:` makes bun symlink the checkout's package without installing its dependencies (their `workspace:*`
  // specifiers only resolve inside the checkout); the package finds them in the checkout's node_modules.
  const spec = (folder: string) => (packages === undefined ? ports.version : `link:${join(packages, folder).split(sep).join("/")}`);

  const id = `com.example.${name}`;
  const title = displayName(name);
  // Only a checkout adds @notcho/ui: no template uses it yet (NOT-402).
  const ui = packages === undefined ? {} : { "@notcho/ui": spec("ui") };
  for (const [path, data] of Object.entries(files(name, id, title, args, spec, ui))) {
    ports.writeFile(join(folder, ...path.split("/")), data);
  }
  ports.mkdir(join(folder, "assets"));
  const from = repo === undefined ? "" : `, with the packages of ${repo}`;
  const app = args.standalone ? ", as a standalone app" : "";
  ports.out(`${TITLE}: created ${title} (${id}) from the ${args.template} template in ${folder}${from}${app}`);
  const where = relative(ports.cwd, folder);
  for (const line of ["Next:", `  cd ${where.includes(" ") ? `"${where}"` : where}`, "  bun install", "  bun run dev"]) ports.out(line);
  return EXIT.ok;
}

const LOCAL_PACKAGES = ["sdk", "cli", "testing", "ui"];

type Options = { path: string; template: TemplateName; standalone: boolean; local: string | undefined };
type Args = Options | { error: string; usage?: true };

function parse(argv: readonly string[]): Args {
  let path: string | undefined;
  let template: string = "minimal";
  let local: string | undefined;
  let standalone = false;
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i] as string;
    if (arg === "--template") {
      const value = argv[++i];
      if (value === undefined) return { error: "--template needs a template name.", usage: true };
      template = value;
    } else if (arg === "--standalone") standalone = true;
    else if (arg === "--local") {
      local = argv[++i];
      if (local === undefined) return { error: "--local needs the path of a notcho checkout.", usage: true };
    } else if (arg.startsWith("-")) return { error: `unknown option "${arg}".`, usage: true };
    else if (path === undefined) path = arg;
    else return { error: `unexpected argument "${arg}".`, usage: true };
  }
  if (path === undefined) return { error: `name the plugin: ${TITLE} my-plugin`, usage: true };
  if (!Object.hasOwn(TEMPLATES, template)) {
    const list = `${NAMES.slice(0, -1).join(", ")} and ${NAMES.at(-1)}`;
    return { error: `unknown template "${template}"; the templates are ${list}.` };
  }
  return { path, template: template as TemplateName, standalone, local };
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
  // An array's objects stay on its line, as Biome keeps short ones: tsconfig.json's references.
  if (Array.isArray(value)) return `[${value.map((item) => formatJson(item, indent).replace(/\n\s*/g, " ")).join(", ")}]`;
  if (typeof value !== "object") return JSON.stringify(value);
  const inner = `${indent}  `;
  const members = Object.entries(value).map(([key, member]) => `${inner}${JSON.stringify(key)}: ${formatJson(member, inner)}`);
  return `{\n${members.join(",\n")}\n${indent}}`;
}

/** Every file of the project, by project-relative path. */
function files(
  name: string,
  id: string,
  title: string,
  { template, standalone }: Options,
  spec: (folder: string) => string,
  ui: Record<string, string>,
): Record<string, string | Uint8Array> {
  const { about, manifest, files: sources } = TEMPLATES[template];
  // A standalone app's (spec §15.8): the manifest's `app` section names its icon, which the developer replaces.
  const app = standalone ? { app: { name: title, bundleId: id, icon: "assets/icon.png" } } : {};
  return {
    "notcho.json": json({
      $schema: "https://notchonotcho.dev/schema/manifest-v1.json",
      schemaVersion: 1,
      id,
      name: title,
      version: "0.1.0",
      description: "A notcho plugin",
      category: "widget",
      presentation: "on-demand",
      engines: { notcho: "^1.0.0" },
      ...manifest,
      ...app,
    }),
    "package.json": json({
      name,
      version: "0.1.0",
      private: true,
      type: "module",
      scripts: {
        // tsconfig.src.json lists .notcho/es2023.d.ts, so the project type-checks before its first build.
        postinstall: "notcho types",
        dev: "notcho dev",
        build: "notcho build",
        test: "tsc -p tsconfig.test.json && notcho test",
        pack: "notcho pack",
        lint: "biome check .",
        ...(standalone ? APP_SCRIPTS : {}),
      },
      dependencies: { "@notcho/sdk": spec("sdk"), ...ui },
      devDependencies: {
        "@biomejs/biome": BIOME,
        "@notcho/cli": spec("cli"),
        "@notcho/test": spec("testing"),
        "@types/bun": BUN_TYPES,
        typescript: TYPESCRIPT,
      },
    }),
    // Solution-style: an editor type-checks each file with the config that includes it, the sources' or the tests'.
    // Bun reads only tsconfig.json, so its JSX settings are here too, for bun build and bun test.
    "tsconfig.json": json({
      compilerOptions: { jsx: "react-jsx", jsxImportSource: "@notcho/sdk" },
      files: [],
      references: [{ path: "./tsconfig.src.json" }, { path: "./tsconfig.test.json" }],
    }),
    // The sandbox has only ES2023 and the globals of §11.6, so plugins compile against exactly those (`notcho types`,
    // on install, and `notcho build` write .notcho/es2023.d.ts from the project's TypeScript). Tests run in Bun, so
    // they aren't compiled with them.
    "tsconfig.src.json": json({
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
      // .notcho/env.d.ts types process.env's NOTCHO_PUBLIC_ variables, which the build inlines; written with the library.
      files: [".notcho/es2023.d.ts", ".notcho/env.d.ts", "node_modules/@notcho/sdk/sandbox.d.ts"],
      include: ["src"],
      exclude: ["src/**/*.test.tsx"],
    }),
    // Tests run in Bun: they compile against its types, with @notcho/test's matchers on `expect` (`notcho test` preloads them).
    "tsconfig.test.json": json({
      compilerOptions: {
        target: "ES2023",
        module: "ESNext",
        moduleResolution: "bundler",
        strict: true,
        noEmit: true,
        allowImportingTsExtensions: true,
        types: ["bun"],
        jsx: "react-jsx",
        jsxImportSource: "@notcho/sdk",
      },
      files: ["node_modules/@notcho/test/bun.d.ts"],
      include: ["src/**/*.test.tsx"],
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
    ".gitignore": "node_modules/\ndist/\n.notcho/\n*.notchoplugin\n.env*.local\n",
    ".env.example": `# Copy to .env.local (not committed) and fill it in; .env.<mode> and .env.<mode>.local are for one mode.
# Only NOTCHO_PUBLIC_ variables reach the plugin, as process.env.NOTCHO_PUBLIC_GREETING, and anyone can read them
# in the bundle: never put a secret here.
NOTCHO_PUBLIC_GREETING=Hello
`,
    "notcho.config.ts": `// Flavors build the plugin as separate plugins that install side by side, e.g. notcho dev --flavor staging.
// Each may add to the manifest's id and version, replace its name and network allowlist, and pick the mode
// whose .env files it reads. See https://notchonotcho.dev/docs/environments
export default {
  flavors: {
    staging: { idSuffix: ".staging", name: "${title} Staging", versionSuffix: "-staging", mode: "staging" },
  },
};
`,
    "README.md": `# ${title}

A [notcho](https://notchonotcho.dev) plugin ${about}

Run \`bun install\` once, then:

- \`bun run dev\` runs it in the simulator and reloads it when you save.
- \`bun run test\` type-checks and runs \`src/index.test.tsx\` against the real core.
- \`bun run build\` type-checks, bundles and validates it; \`bun run pack\` makes \`${id}-0.1.0.notchoplugin\`.

Its id, \`${id}\`, is in \`notcho.json\`: change \`com.example\` to a domain of yours before you publish it.
${standalone ? appReadme(title) : ""}`,
    // Codex, OpenCode and most agents read AGENTS.md; Claude Code reads CLAUDE.md, which imports it.
    "AGENTS.md": agentGuide(title) + (standalone ? APP_GUIDE : ""),
    "CLAUDE.md": "@AGENTS.md\n",
    ...sources,
    ...(standalone ? { "assets/icon.png": placeholderIcon() } : {}),
  };
}

/** A standalone app's scripts (spec §18): its development build, its release build, and the release signed, notarized and in a DMG. */
const APP_SCRIPTS = {
  "dev:standalone": "notcho dev --standalone",
  "build:app": "notcho build --app",
  // The credentials come from the environment, so none is written in the project (docs/standalone.md).
  sign: 'notcho build --app --dmg --sign "$DEVELOPER_ID" --notarize --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER" --key "$ASC_KEY_PATH"',
};

const appReadme = (title: string) => `
## The standalone app

It also ships as a Mac app of its own, \`${title}.app\`. Its name, bundle id and icon are in \`notcho.json\`'s \`app\` section; replace \`assets/icon.png\` with your own square PNG of 1024 px.

- \`bun run dev:standalone\` runs it in a development build of the app and reloads it when you save.
- \`bun run build:app\` makes \`dist/${title}.app\`, signed to run on your own Mac.
- \`bun run sign\` signs it with your Developer ID, notarizes it with Apple and puts it in \`dist/${title}.dmg\`. It reads \`DEVELOPER_ID\` (your Developer ID Application identity), \`ASC_KEY_ID\`, \`ASC_ISSUER\` and \`ASC_KEY_PATH\` (an App Store Connect API key) from the environment.

The guide, from here to a notarized DMG and a release from GitHub Actions: https://notchonotcho.dev/docs/standalone
`;

/** What a coding agent needs to know of the standalone app. */
const APP_GUIDE = `
## The standalone app

The plugin also ships as a Mac app of its own (\`notcho build --app\`), which runs it without notcho installed.

- Its name, bundle id and icon are in \`notcho.json\`'s \`app\` section (also \`version\`, \`copyright\`, \`category\` and \`minimumSystemVersion\`; each defaults from the plugin's fields). The icon, \`assets/icon.png\`, must be a square PNG of at least 1024 px: \`notcho validate\` checks it.
- \`bun run dev:standalone\` runs a development build of the app that reloads on save (macOS only; the first time, the user turns on Developer Mode in its menu bar item). \`bun run build:app\` makes the release app in \`dist/\`.
- \`bun run sign\` signs, notarizes and packs it into a DMG with credentials from \`DEVELOPER_ID\`, \`ASC_KEY_ID\`, \`ASC_ISSUER\` and \`ASC_KEY_PATH\`. Never write them into the project.
- The plugin can't tell whether it runs in notcho.app or its own app: write it the same way.

The guide: https://notchonotcho.dev/docs/standalone
`;

/** What a coding agent needs to change the plugin and check its work: the model, the sandbox's rules, the loop and the tests. */
const agentGuide = (title: string) => `# ${title}

A notcho plugin: a small app that runs in a sandbox and draws beside the notch and in the panel the notch opens into.

## The plugin

- \`src/index.tsx\` default-exports \`definePlugin({ compact: { leading, trailing }, expanded, onLoad })\` from \`@notcho/sdk\`. Each slot is a component that returns notcho components (\`Stack\`, \`Text\`, \`Icon\`, \`Button\`, …), not HTML.
- Hooks work as in React. State both slots read lives in a \`store()\`, read with \`useStore\`.
- The plugin shows beside the notch only while it is active: \`notch.setActive(true)\`.
- \`notcho.json\` is the manifest: id, name, version and permissions.
- The SDK's types are in \`node_modules/@notcho/sdk\`.
- Check what the host can do with \`ctx.supports(feature)\` in \`onLoad\`, never by OS or version. Follow an OS's conventions (labels, shortcuts, look) with \`usePlatform()\` (\`isMacOS\`, \`isWindows\`, \`isLinux\`; the same fields are on \`ctx\`), and handle an OS none of them names.
- Show text with \`t(id, args)\`, its messages in \`locales/en.json\` (\`"files": "{count, plural, one {# file} other {# files}}"\`); translate by adding \`locales/<language>.json\` with the same ids. \`notcho validate\` fails an id or argument \`locales/en.json\` lacks.
- Respect the user's preferences with \`usePreferences()\`: \`reduceMotion\`, \`increaseContrast\`, \`colorScheme\`, \`languages\` and \`layoutDirection\`.
- Give every \`Pressable\` an \`accessibilityLabel\` and every \`Image\` an \`accessibilityValue\` (or \`accessibilityHidden\` for decoration): \`notcho validate\` fails without them, and warns when a hex text colour on a hex background is under 4.5:1.

## Environments and flavors

- \`process.env.NOTCHO_PUBLIC_*\` variables come from \`.env\`, \`.env.local\`, \`.env.<mode>\` and \`.env.<mode>.local\` and are inlined into the bundle, so anyone can read them: never put a secret there. Other variables never reach the plugin.
- The mode is \`development\` for \`notcho dev\` and \`notcho test\`, \`production\` for \`notcho build\` and \`notcho pack\`, or \`--mode <name>\`. \`isDevelopment\` and \`mode\` from \`@notcho/sdk\` say which.
- \`notcho.config.ts\` defines flavors (an id suffix, name, version suffix, network allowlist and mode each); build any of them with \`--flavor <name>\`.

## The sandbox

- There is no DOM, Node, Bun, \`Intl\`, \`eval\` or dynamic \`import\`. There are the ES2023 built-ins and these web APIs: \`console\`, \`setTimeout\`, \`clearTimeout\`, \`setInterval\`, \`clearInterval\`, \`queueMicrotask\`, \`fetch\`, \`Headers\`, \`Request\`, \`Response\`, \`AbortController\`, \`AbortSignal\`, \`URL\`, \`URLSearchParams\`, \`TextEncoder\`, \`TextDecoder\`, \`atob\`, \`btoa\`, \`structuredClone\`, \`crypto.getRandomValues\`, \`crypto.randomUUID\`, \`performance.now\`. \`tsconfig.src.json\` compiles against exactly these, so anything else fails the build.
- Each API below needs its permission in \`notcho.json\`'s \`permissions\`: \`storage\` (\`storage\`, \`persistedStore\`), \`network\` (\`fetch\`, with each host in \`network.hosts\`), \`clipboard.read\`, \`clipboard.write\`, \`openUrl\` and \`notch.alert\` (\`notch.expand\`). Declare only what the code uses: validation fails on a missing one and warns on an unused one.
- A job gets 50 ms of CPU, the heap 64 MB, and a slot's tree at most 2,000 nodes, 32 levels deep.

## Check your work

1. \`bun run test\` type-checks the tests and runs \`src/index.test.tsx\` against the real core.
2. \`bun run build\` type-checks against the sandbox, bundles and validates. \`bunx notcho build --json\` prints what it finds as JSON.
3. \`bun run lint\` runs Biome; \`bunx biome check --write .\` fixes formatting.
4. \`bun run pack\` makes the \`.notchoplugin\` file to share.

\`bun run dev\` runs the plugin in the simulator for a person to look at. A save hot-reloads it, keeping each component's state while its hooks stay the same; in that terminal \`r\` hot-reloads, \`R\` hot-restarts (everything afresh but persisted storage) and \`h\` lists the other keys. When a tool is missing, \`bunx notcho doctor --json\` says which and how to install it.

## Tests

Tests use \`@notcho/test\`: \`render\` loads the plugin in the real core, on virtual time.

\`\`\`ts
const rendered = await render(plugin, { fetch: [{ url: "https://api.example.com/quote", body: "Hi" }] });
expect(rendered.getTree("compactLeading")).toMatchObject({ type: "Icon" });
await rendered.expand();
await rendered.press(rendered.getByText("Start"));
await rendered.advanceTime(60_000);
expect(rendered).toContainText("24:00");
expect(rendered.errors).toEqual([]);
await rendered.unmount();
\`\`\`

Plugins run as macOS in tests; \`render(plugin, { platform: "windows" })\` tests another OS, and \`render(plugin, { preferences: { colorScheme: "dark" } })\` other preferences.

\`DateText\` and \`Timer\` are drawn by the host, so check their props with \`toHaveNode\`, not their text.

## Docs

Every guide in one file: https://notchonotcho.dev/llms-full.txt (an index: https://notchonotcho.dev/llms.txt).
`;
