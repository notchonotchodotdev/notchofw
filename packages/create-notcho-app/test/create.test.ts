import { join, resolve, sep } from "node:path";
import { crc32, inflateSync } from "node:zlib";
import { describe, expect, it } from "vitest";
import { WEB_GLOBALS } from "../../cli/src/globals.ts";
import { create, displayName, EXIT } from "../src/create.ts";
import { placeholderIcon } from "../src/icon.ts";
import type { Ports } from "../src/ports.ts";

// Absolute on every OS (with the drive on Windows), as a real working directory is.
const cwd = resolve("/", "Users", "me", "my plugins");

/** In-memory ports: `folders` exist with the entries given; written files and made folders are recorded. */
function fake(folders: Record<string, string[]> = {}) {
  const files = new Map<string, string | Uint8Array>();
  const made: string[] = [];
  const out: string[] = [];
  const err: string[] = [];
  const ports: Ports = {
    cwd,
    version: "0.7.0",
    entries: (dir) => folders[dir],
    mkdir: (dir) => void made.push(dir),
    writeFile: (path, data) => void files.set(path, data),
    out: (line) => void out.push(line),
    err: (line) => void err.push(line),
  };
  const json = (path: string) => JSON.parse(files.get(path) as string);
  return { ports, files, made, out, err, json };
}

describe("create-notcho-app (spec §18)", () => {
  it("prints its usage for --help, -h and no arguments, needing a name for the last", async () => {
    for (const argv of [["--help"], ["-h"]]) {
      const { ports, out } = fake();
      expect(await create(argv, ports)).toBe(EXIT.ok);
      expect(out).toEqual([
        "Usage: create-notcho-app <name> [--template minimal|timer|network-widget] [--standalone] [--local <repo>]",
        "",
        "Creates a notcho plugin project in the folder <name>. Templates:",
        "  minimal         a plugin that says hello (the default)",
        "  timer           a countdown with Start, Pause and Reset",
        "  network-widget  a widget that fetches from a server",
        "",
        "--standalone also makes it a standalone Mac app of its own: an app section, an icon to replace, and scripts",
        "to develop, build, sign and notarize it.",
        "--local <repo> takes @notcho/sdk, @notcho/ui, @notcho/cli and @notcho/test from a checkout of the notcho repository",
        "(one you have run `bun install` in) instead of npm.",
      ]);
    }
    const { ports, err } = fake();
    expect(await create([], ports)).toBe(EXIT.usage);
    expect(err).toEqual([
      "create-notcho-app: name the plugin: create-notcho-app my-plugin",
      "Usage: create-notcho-app <name> [--template minimal|timer|network-widget] [--standalone] [--local <repo>]",
    ]);
  });

  it("generates the minimal template by default, with the manifest, package, tsconfig, Biome and README", async () => {
    const { ports, files, made, out, json } = fake();
    expect(await create(["focus-timer"], ports)).toBe(EXIT.ok);
    const at = (path: string) => join(cwd, "focus-timer", ...path.split("/"));
    expect([...files.keys()].sort()).toEqual(
      [
        ".env.example",
        ".gitignore",
        "AGENTS.md",
        "CLAUDE.md",
        "README.md",
        "biome.json",
        "locales/en.json",
        "notcho.config.ts",
        "notcho.json",
        "package.json",
        "src/index.test.tsx",
        "src/index.tsx",
        "tsconfig.json",
        "tsconfig.src.json",
        "tsconfig.test.json",
      ]
        .map(at)
        .sort(),
    );
    expect(made).toEqual([at("assets")]);
    expect(json(at("notcho.json"))).toEqual({
      $schema: "https://notchonotcho.dev/schema/manifest-v1.json",
      schemaVersion: 1,
      id: "com.example.focus-timer",
      name: "Focus Timer",
      version: "0.1.0",
      description: "A notcho plugin",
      category: "widget",
      presentation: "on-demand",
      engines: { notcho: "^1.0.0" },
      permissions: [],
    });
    expect(json(at("package.json"))).toEqual({
      name: "focus-timer",
      version: "0.1.0",
      private: true,
      type: "module",
      scripts: {
        // Writes .notcho/es2023.d.ts, which tsconfig.src.json lists, so the project type-checks before its first build.
        postinstall: "notcho types",
        dev: "notcho dev",
        build: "notcho build",
        test: "tsc -p tsconfig.test.json && notcho test",
        pack: "notcho pack",
        lint: "biome check .",
      },
      dependencies: { "@notcho/sdk": "0.7.0" },
      devDependencies: {
        "@biomejs/biome": "2.6.12",
        "@notcho/cli": "0.7.0",
        "@notcho/test": "0.7.0",
        "@types/bun": "1.5.0",
        typescript: "7.1.2",
      },
    });
    // The tests run in Bun, so they compile against Bun's types, with @notcho/test's matchers on its expect.
    expect(files.get(at("tsconfig.test.json"))).toBe(`{
  "compilerOptions": {
    "target": "ES2023",
    "module": "ESNext",
    "moduleResolution": "bundler",
    "strict": true,
    "noEmit": true,
    "allowImportingTsExtensions": true,
    "types": ["bun"],
    "jsx": "react-jsx",
    "jsxImportSource": "@notcho/sdk"
  },
  "files": ["node_modules/@notcho/test/bun.d.ts"],
  "include": ["src/**/*.test.tsx"]
}
`);
    // Solution-style, so an editor finds the sources' and the tests' own settings; written as Biome formats JSON.
    // Bun reads only tsconfig.json, so it keeps the JSX settings bun build and bun test need.
    expect(files.get(at("tsconfig.json"))).toBe(`{
  "compilerOptions": {
    "jsx": "react-jsx",
    "jsxImportSource": "@notcho/sdk"
  },
  "files": [],
  "references": [{ "path": "./tsconfig.src.json" }, { "path": "./tsconfig.test.json" }]
}
`);
    expect(files.get(at("tsconfig.src.json"))).toBe(`{
  "compilerOptions": {
    "target": "ES2023",
    "module": "ESNext",
    "moduleResolution": "bundler",
    "strict": true,
    "noEmit": true,
    "allowImportingTsExtensions": true,
    "noLib": true,
    "types": [],
    "jsx": "react-jsx",
    "jsxImportSource": "@notcho/sdk"
  },
  "files": [".notcho/es2023.d.ts", ".notcho/env.d.ts", "node_modules/@notcho/sdk/sandbox.d.ts"],
  "include": ["src"],
  "exclude": ["src/**/*.test.tsx"]
}
`);
    expect(json(at("biome.json"))).toEqual({
      $schema: "https://biomejs.dev/schemas/2.6.12/schema.json",
      files: { includes: ["**", "!**/node_modules", "!dist", "!.notcho"] },
      formatter: { indentStyle: "space", lineWidth: 120 },
      linter: { rules: { preset: "recommended", correctness: { useHookAtTopLevel: "error", useExhaustiveDependencies: "error" } } },
    });
    expect(files.get(at(".gitignore"))).toBe("node_modules/\ndist/\n.notcho/\n*.notchoplugin\n.env*.local\n");
    // Only NOTCHO_PUBLIC_ variables are bundled; the example names one, and the config one flavor in its own mode.
    expect(files.get(at(".env.example"))).toContain("\nNOTCHO_PUBLIC_GREETING=Hello\n");
    expect(files.get(at("notcho.config.ts"))).toContain(
      'staging: { idSuffix: ".staging", name: "Focus Timer Staging", versionSuffix: "-staging", mode: "staging" },',
    );
    expect(files.get(at("README.md"))).toContain("# Focus Timer\n\nA [notcho](https://notchonotcho.dev) plugin that says hello: a sun and");
    expect(files.get(at("src/index.tsx"))).toContain("definePlugin");
    expect(files.get(at("src/index.test.tsx"))).toContain('import { render } from "@notcho/test";');
    expect(out).toEqual([
      `create-notcho-app: created Focus Timer (com.example.focus-timer) from the minimal template in ${join(cwd, "focus-timer")}`,
      "Next:",
      "  cd focus-timer",
      "  bun install",
      "  bun run dev",
    ]);
  });

  it("writes agent instructions: AGENTS.md, which CLAUDE.md imports, naming only scripts the project has", async () => {
    for (const argv of [["--template", "minimal"], ["--template", "timer"], ["--template", "network-widget"], ["--standalone"]]) {
      const { ports, files, json } = fake();
      expect(await create(["egg", ...argv], ports)).toBe(EXIT.ok);
      const at = (path: string) => join(cwd, "egg", path);
      // Claude Code reads CLAUDE.md, Codex and OpenCode read AGENTS.md: one text for all three.
      expect(files.get(at("CLAUDE.md"))).toBe("@AGENTS.md\n");
      const agents = files.get(at("AGENTS.md")) as string;
      expect(agents).toMatch(/^# Egg\n\nA notcho plugin/);
      for (const topic of [
        "src/index.tsx",
        "notcho.json",
        "permissions",
        "no DOM",
        "@notcho/test",
        "supports(feature)",
        "usePlatform()",
        "NOTCHO_PUBLIC_",
        "--flavor",
        "hot-reloads",
        "{ platform:",
        "usePreferences()",
        "t(id, args)",
        "locales/en.json",
        "{ preferences:",
        "accessibilityLabel",
        "accessibilityValue",
        "https://notchonotcho.dev/llms-full.txt",
      ]) {
        expect(agents).toContain(topic);
      }
      // Every web global the sandbox keeps (the CLI's allowlist, spec §11.6) is named, so the list can't drift.
      for (const name of WEB_GLOBALS) expect(agents).toMatch(new RegExp(`\`${name}[\`.]`));
      expect(agents).toContain("`crypto.getRandomValues`, `crypto.randomUUID`, `performance.now`");
      const scripts = Object.keys(json(at("package.json")).scripts);
      const named = [...agents.matchAll(/`bun run ([\w:]+)/g)].map(([, script]) => script);
      expect(named.length).toBeGreaterThanOrEqual(4);
      for (const script of named) expect(scripts).toContain(script);
    }
  });

  it("with --standalone, adds the app section, a placeholder icon, the app's scripts and how to ship it (spec §15.8)", async () => {
    const { ports, files, made, json, out } = fake();
    expect(await create(["focus-timer", "--standalone", "--template", "timer"], ports)).toBe(EXIT.ok);
    const at = (path: string) => join(cwd, "focus-timer", ...path.split("/"));
    expect(json(at("notcho.json")).app).toEqual({ name: "Focus Timer", bundleId: "com.example.focus-timer", icon: "assets/icon.png" });
    expect(files.get(at("assets/icon.png"))).toEqual(placeholderIcon());
    expect(made).toEqual([at("assets")]);
    expect(json(at("package.json")).scripts).toMatchObject({
      "dev:standalone": "notcho dev --standalone",
      "build:app": "notcho build --app",
      sign: 'notcho build --app --dmg --sign "$DEVELOPER_ID" --notarize --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER" --key "$ASC_KEY_PATH"',
    });
    const readme = files.get(at("README.md")) as string;
    for (const text of ["bun run dev:standalone", "bun run build:app", "bun run sign", "assets/icon.png", "DEVELOPER_ID", "ASC_KEY_PATH"]) {
      expect(readme).toContain(text);
    }
    const agents = files.get(at("AGENTS.md")) as string;
    for (const text of [
      "## The standalone app",
      "`app` section",
      "assets/icon.png",
      "1024",
      "bun run dev:standalone",
      "bun run build:app",
    ]) {
      expect(agents).toContain(text);
    }
    expect(out[0]).toBe(
      `create-notcho-app: created Focus Timer (com.example.focus-timer) from the timer template in ${join(cwd, "focus-timer")}, as a standalone app`,
    );
    // Without it, a plugin for notcho.app: no app section, icon or app scripts, and AGENTS.md doesn't mention them.
    const plain = fake();
    expect(await create(["focus-timer"], plain.ports)).toBe(EXIT.ok);
    expect(plain.json(at("notcho.json")).app).toBeUndefined();
    expect(plain.files.has(at("assets/icon.png"))).toBe(false);
    expect(plain.files.get(at("AGENTS.md"))).toMatch(/\(an index: https:\/\/notchonotcho\.dev\/llms\.txt\)\.\n$/);
    expect(plain.files.get(at("README.md"))).toMatch(/before you publish it\.\n$/);
  });

  it("draws the placeholder icon as a 1024 px square PNG, which notcho validate takes as an app icon", () => {
    const png = Buffer.from(placeholderIcon());
    expect([...png.subarray(0, 8)]).toEqual([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    const chunks: { type: string; data: Buffer }[] = [];
    for (let at = 8; at < png.length; ) {
      const length = png.readUInt32BE(at);
      const body = png.subarray(at + 4, at + 8 + length);
      expect(png.readUInt32BE(at + 8 + length), "its CRC").toBe(crc32(body));
      chunks.push({ type: body.subarray(0, 4).toString("latin1"), data: body.subarray(4) });
      at += 12 + length;
    }
    expect(chunks.map((c) => c.type)).toEqual(["IHDR", "IDAT", "IEND"]);
    const header = chunks[0]?.data as Buffer;
    // 1024 × 1024, 8 bits a channel, RGB, no interlace.
    expect([header.readUInt32BE(0), header.readUInt32BE(4), ...header.subarray(8)]).toEqual([1024, 1024, 8, 2, 0, 0, 0]);
    const pixels = inflateSync(chunks[1]?.data as Buffer);
    const row = Buffer.concat([Buffer.from([0]), Buffer.alloc(1024 * 3, Buffer.from([0x1c, 0x1c, 0x1e]))]);
    expect(pixels.equals(Buffer.concat(Array.from({ length: 1024 }, () => row)))).toBe(true);
    expect(chunks[2]?.data.length).toBe(0);
  });

  it("generates each template with the permissions its code uses, and a README that says what it shows", async () => {
    const timer = fake();
    expect(await create(["--template", "timer", "egg"], timer.ports)).toBe(EXIT.ok);
    expect(timer.json(join(cwd, "egg", "notcho.json"))).toMatchObject({ category: "widget", permissions: [] });
    // An end timestamp the host counts down to, never a count of ticks, so it keeps time across sleep.
    const source = timer.files.get(join(cwd, "egg", "src", "index.tsx"));
    expect(source).toContain("<DateText");
    expect(source).not.toContain("setInterval");
    expect(timer.files.get(join(cwd, "egg", "README.md"))).toContain("plugin that counts down 25 minutes");
    expect(timer.files.get(join(cwd, "egg", "src", "index.test.tsx"))).toContain('import { type Rendered, render } from "@notcho/test";');

    const network = fake();
    expect(await create(["weather", "--template", "network-widget"], network.ports)).toBe(EXIT.ok);
    expect(network.json(join(cwd, "weather", "notcho.json"))).toMatchObject({
      permissions: ["network"],
      network: { hosts: ["api.example.com"] },
    });
    expect(network.files.get(join(cwd, "weather", "src", "index.tsx"))).toContain("fetch(");
    expect(network.files.get(join(cwd, "weather", "README.md"))).toContain("plugin that fetches a quote");
    expect(network.files.get(join(cwd, "weather", "src", "index.test.tsx"))).toContain("toContainText(");
  });

  it("refuses an unknown template, listing the ones there are", async () => {
    const { ports, err, files } = fake();
    expect(await create(["egg", "--template", "clock"], ports)).toBe(EXIT.usage);
    expect(err).toEqual(['create-notcho-app: unknown template "clock"; the templates are minimal, timer and network-widget.']);
    expect(files.size).toBe(0);
  });

  it("refuses a wrong command line", async () => {
    for (const [argv, message] of [
      [["egg", "--template"], "--template needs a template name"],
      [["egg", "--force"], 'unknown option "--force"'],
      [["egg", "more"], 'unexpected argument "more"'],
      [["egg", "--local"], "--local needs the path of a notcho checkout"],
    ] as const) {
      const { ports, err } = fake();
      expect(await create(argv, ports), argv.join(" ")).toBe(EXIT.usage);
      expect(err).toEqual([
        `create-notcho-app: ${message}.`,
        "Usage: create-notcho-app <name> [--template minimal|timer|network-widget] [--standalone] [--local <repo>]",
      ]);
    }
  });

  it("refuses an invalid project name, saying what a name may be", async () => {
    for (const name of ["My Plugin", "egg.", "egg-", "egg_timer", "Égg", "egg--timer", "a".repeat(41), "."]) {
      const { ports, err, files } = fake();
      expect(await create([name], ports), name).toBe(EXIT.usage);
      expect(err).toEqual([
        `create-notcho-app: "${name}" can't name a plugin: use 1 to 40 lowercase letters, digits and single dashes, starting and ending with a letter or digit, e.g. my-plugin.`,
      ]);
      expect(files.size).toBe(0);
    }
    expect(await create(["a".repeat(40)], fake().ports)).toBe(EXIT.ok);
  });

  it("refuses a device name Windows reserves, which can't be a folder there", async () => {
    for (const name of ["con", "prn", "aux", "nul", "com1", "com9", "lpt1", "lpt9"]) {
      const { ports, err, files } = fake();
      expect(await create([name], ports), name).toBe(EXIT.usage);
      expect(err).toEqual([
        `create-notcho-app: "${name}" can't name a plugin: Windows reserves it for a device; pick another, e.g. my-plugin.`,
      ]);
      expect(files.size).toBe(0);
    }
    for (const name of ["con-app", "com10", "lpt0", "console"]) expect(await create([name], fake().ports), name).toBe(EXIT.ok);
  });

  it("creates the project in a path's last folder, with spaces in the path", async () => {
    const { ports, json, out } = fake();
    expect(await create([join("my work", "egg-2")], ports)).toBe(EXIT.ok);
    expect(json(join(cwd, "my work", "egg-2", "package.json")).name).toBe("egg-2");
    expect(out).toContain(`  cd "${join("my work", "egg-2")}"`);
  });

  it("refuses a folder that exists and isn't empty, and uses an empty one", async () => {
    const target = join(cwd, "egg");
    const busy = fake({ [target]: ["notes.txt"] });
    expect(await create(["egg"], busy.ports)).toBe(EXIT.failure);
    expect(busy.err).toEqual([`create-notcho-app: ${target} already exists and isn't empty; pick another name or empty it.`]);
    expect(busy.files.size).toBe(0);

    const empty = fake({ [target]: [] });
    expect(await create(["egg"], empty.ports)).toBe(EXIT.ok);
  });

  it("with --local, takes the @notcho packages from a checkout, linked by absolute path (spec §18)", async () => {
    const repo = join(cwd, "..", "notcho repo");
    const checkout = { [join(repo, "packages")]: ["cli", "create-notcho-app", "sdk", "testing", "ui"] };
    for (const argv of [
      ["egg", "--local", join("..", "notcho repo")],
      ["--local", repo, "egg"],
    ]) {
      const { ports, json, out } = fake(checkout);
      expect(await create(argv, ports), argv.join(" ")).toBe(EXIT.ok);
      // Forward slashes on every OS, as the link: protocol takes them.
      const link = (folder: string) => `link:${join(repo, "packages", folder).split(sep).join("/")}`;
      const pkg = json(join(cwd, "egg", "package.json"));
      expect(pkg.dependencies).toEqual({ "@notcho/sdk": link("sdk"), "@notcho/ui": link("ui") });
      expect(pkg.devDependencies).toEqual({
        "@biomejs/biome": "2.6.12",
        "@notcho/cli": link("cli"),
        "@notcho/test": link("testing"),
        "@types/bun": "1.5.0",
        typescript: "7.1.2",
      });
      expect(out[0]).toBe(
        `create-notcho-app: created Egg (com.example.egg) from the minimal template in ${join(cwd, "egg")}, with the packages of ${repo}`,
      );
    }
  });

  it("refuses a --local folder that isn't a notcho checkout, writing nothing", async () => {
    const repo = join(cwd, "elsewhere");
    for (const folders of [{}, { [join(repo, "packages")]: ["sdk", "cli"] }, { [join(repo, "packages")]: ["sdk", "cli", "testing"] }]) {
      const { ports, err, files, made } = fake(folders);
      expect(await create(["egg", "--local", repo], ports)).toBe(EXIT.failure);
      expect(err).toEqual([
        `create-notcho-app: ${repo} isn't a checkout of the notcho repository: it needs packages/sdk, packages/cli, packages/testing and packages/ui.`,
      ]);
      expect(files.size).toBe(0);
      expect(made).toEqual([]);
    }
  });

  it("turns a name into the display name", () => {
    expect(displayName("my-plugin")).toBe("My Plugin");
    expect(displayName("egg2-go")).toBe("Egg2 Go");
    expect(displayName("x")).toBe("X");
  });
});
