import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { buildCommand } from "../src/build.ts";
import { EXIT } from "../src/cli.ts";
import type { EntryKind } from "../src/ports.ts";
import { type AppInfo, icns, infoPlist, PLACEHOLDER_ICON, withApp } from "../src/standalone.ts";
import { fakePorts } from "./fakes.ts";

const root = join("/", "Users", "me", "my plugin");
const at = (path: string) => join(root, ...path.split("/"));
const manifest = {
  schemaVersion: 1,
  id: "com.example.focus",
  name: "Focus",
  version: "1.0.0",
  category: "widget",
  presentation: "on-demand",
  engines: { notcho: "^1.0.0" },
};
const PACKAGE = "com.example.focus-1.0.0.notchoplugin";
const NATIVE = join("/", "nm", "cli-darwin-arm64");
const NOTCHO = join(NATIVE, "bin", "notcho");
const TEMPLATE = join("/", "cache dir", "app-macos");
const APP = at("dist/Focus.app");
const PLIST = `<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
\t<key>CFBundleExecutable</key>
\t<string>notcho</string>
\t<key>CFBundleName</key>
\t<string>notcho</string>
\t<key>CFBundleVersion</key>
\t<string>42</string>
\t<key>LSUIElement</key>
\t<true/>
\t<key>NSHumanReadableCopyright</key>
\t<string>old</string>
\t<key>NotchoRuntimeVersion</key>
\t<string>1.2.0</string>
</dict>
</plist>
`;
const ICON = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 1, 2, 3]);
const PLACEHOLDER = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 9]);
const DEFAULTS: AppInfo = {
  name: "Focus",
  bundleId: "com.example.focus",
  icon: null,
  version: "1.0.0",
  copyright: null,
  category: "utilities",
  minimumSystemVersion: "14.0",
};

/** A template at the CLI's version, its checksums right (the template's own tests cover them). */
function template(): Record<string, string> {
  const files: Record<string, string> = {
    "notcho.app/Contents/Info.plist": PLIST,
    "notcho.app/Contents/MacOS/notcho": "binary",
    "notcho.app/Contents/Resources/Assets.car": "assets",
    "notcho.entitlements": "<plist/>",
  };
  const sha = (text: string) => createHash("sha256").update(text).digest("hex");
  const sums = Object.entries(files).map(([file, text]) => `${sha(text)}  ${file}\n`);
  return Object.fromEntries(
    Object.entries({ ...files, "package.json": JSON.stringify({ version: "1.2.3" }), SHA256SUMS: sums.join("") }).map(([file, text]) => [
      join(TEMPLATE, ...file.split("/")),
      text,
    ]),
  );
}

interface Options {
  platform?: NodeJS.Platform;
  native?: boolean;
  app?: AppInfo;
  appInfo?: { code: number; stderr: string };
  codesign?: { code: number; stderr: string };
  buildFails?: boolean;
  env?: Record<string, string>;
}

/** A plugin project that builds and packs, with the native notcho installed and the template in NOTCHO_APP_TEMPLATE. */
function project(files: Record<string, string | Uint8Array> = {}, options: Options = {}, kinds: Record<string, EntryKind> = {}) {
  const { platform = "darwin", native = true, app = DEFAULTS, buildFails = false } = options;
  const fake = fakePorts({
    cwd: root,
    platform,
    arch: platform === "win32" ? "x64" : "arm64",
    env: { NOTCHO_APP_TEMPLATE: TEMPLATE, ...options.env },
    packages: native ? { "@notcho/cli-darwin-arm64": NATIVE, "@notcho/cli-linux-arm64": NATIVE, "@notcho/cli-win32-x64": NATIVE } : {},
    files: {
      ...Object.fromEntries(
        Object.entries({
          "notcho.json": JSON.stringify(manifest),
          "src/index.ts": "export default {};",
          "node_modules/@notcho/sdk/package.json": JSON.stringify({ version: "0.4.2" }),
          ...files,
        }).map(([name, data]) => [at(name), data]),
      ),
      ...(native && { [NOTCHO]: "", [`${NOTCHO}.exe`]: "" }),
      ...template(),
      [PLACEHOLDER_ICON]: PLACEHOLDER,
    },
    kinds: Object.fromEntries(Object.entries(kinds).map(([name, kind]) => [at(name), kind])),
    run: (call) => {
      if (call.command === "codesign") return options.codesign;
      if (call.args[0] === "--version") return { stdout: "1.4.5\n" };
      if (call.args[0] === "verify-package") return undefined;
      if (call.args[0] === "sign-package") return { code: 3, stderr: "notcho: no signing key\n" };
      if (call.args[0] === "app-info") return options.appInfo ?? { stdout: `${JSON.stringify(app)}\n` };
      if (buildFails) return { code: 1, stderr: "boom" };
      fake.files.set(at("dist/index.js"), "export default {};");
      fake.files.set(at("dist/index.js.map"), "{}");
      return undefined;
    },
  });
  return fake;
}

async function buildApp(fake: ReturnType<typeof project>, flags = ["--app"]) {
  const code = await withApp(buildCommand(fake.ports), fake.ports).run({
    project: root,
    projects: [root],
    flags: new Set(flags),
    operands: [],
  });
  return { code, out: fake.out, err: fake.err };
}

const text = (fake: ReturnType<typeof project>, path: string) => fake.ports.readText(join(APP, ...path.split("/")));
const PACKED = [
  "notcho build: wrote dist/index.js, dist/index.js.map and dist/notcho.json",
  "notcho build: no problems found",
  "notcho pack: no problems found",
  `notcho pack: wrote ${PACKAGE} (3 files)`,
];

describe("notcho build --app (spec §15.8, §18)", () => {
  it("adds --app to notcho build, which builds as before without it", async () => {
    const fake = project();
    const command = withApp(buildCommand(fake.ports), fake.ports);
    expect(command.flags["--app"]).toBe("also pack the plugin into its standalone macOS app, dist/<app name>.app");
    expect(command.flags["--json"]).toBeDefined();
    expect(await buildApp(fake, [])).toEqual({ code: EXIT.ok, out: PACKED.slice(0, 2), err: [] });
    expect(fake.files.has(APP)).toBe(false);
  });

  it("assembles the app from the template: Info.plist, icon, plugin, config, ad hoc signature", async () => {
    const fake = project({}, { app: { ...DEFAULTS, copyright: "Copyright © Ann & Bo <ab>", category: "developer-tools" } });
    expect(await buildApp(fake)).toEqual({ code: EXIT.ok, out: [...PACKED, "notcho build --app: wrote dist/Focus.app"], err: [] });
    expect(fake.runs.find((call) => call.args[0] === "app-info")).toEqual({
      command: NOTCHO,
      args: ["app-info", at("dist/notcho.json")],
      cwd: root,
    });
    const plist = text(fake, "Contents/Info.plist") as string;
    expect(plist).toBe(`<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
\t<key>CFBundleExecutable</key>
\t<string>notcho</string>
\t<key>LSUIElement</key>
\t<true/>
\t<key>NotchoRuntimeVersion</key>
\t<string>1.2.0</string>
\t<key>CFBundleName</key>
\t<string>Focus</string>
\t<key>CFBundleDisplayName</key>
\t<string>Focus</string>
\t<key>CFBundleIdentifier</key>
\t<string>com.example.focus</string>
\t<key>CFBundleShortVersionString</key>
\t<string>1.0.0</string>
\t<key>CFBundleVersion</key>
\t<string>1.0.0</string>
\t<key>NSHumanReadableCopyright</key>
\t<string>Copyright © Ann &amp; Bo &lt;ab&gt;</string>
\t<key>LSApplicationCategoryType</key>
\t<string>public.app-category.developer-tools</string>
\t<key>LSMinimumSystemVersion</key>
\t<string>14.0</string>
\t<key>CFBundleIconFile</key>
\t<string>AppIcon</string>
</dict>
</plist>
`);
    expect(text(fake, "Contents/MacOS/notcho")).toBe("binary");
    expect(text(fake, "Contents/Resources/Assets.car")).toBe("assets");
    expect(fake.files.get(join(APP, "Contents", "Resources", "AppIcon.icns"))).toEqual(icns(PLACEHOLDER));
    expect(fake.files.get(join(APP, "Contents", "Resources", "Plugins", PACKAGE))).toEqual(fake.files.get(at(PACKAGE)));
    expect(JSON.parse(text(fake, "Contents/Resources/notcho-app.json") as string)).toEqual({
      plugin: `Plugins/${PACKAGE}`,
      app: { ...DEFAULTS, copyright: "Copyright © Ann & Bo <ab>", category: "developer-tools" },
    });
    expect(fake.runs.at(-1)).toEqual({
      command: "codesign",
      args: ["--force", "--sign", "-", "--options", "runtime", "--entitlements", join(TEMPLATE, "notcho.entitlements"), APP],
      cwd: root,
    });
  });

  it("makes the icon from the app's own PNG", async () => {
    const fake = project({ "assets/icon.png": ICON }, { app: { ...DEFAULTS, icon: "assets/icon.png" } });
    expect((await buildApp(fake)).code).toBe(EXIT.ok);
    expect(fake.files.get(join(APP, "Contents", "Resources", "AppIcon.icns"))).toEqual(icns(ICON));
  });

  it("fails when the app's icon isn't there", async () => {
    const fake = project({}, { app: { ...DEFAULTS, icon: "assets/icon.png" } });
    expect(await buildApp(fake)).toEqual({
      code: EXIT.failure,
      out: PACKED,
      err: ["notcho build --app: the app's icon, assets/icon.png, isn't there"],
    });
    expect(fake.files.has(APP)).toBe(false);
  });

  it("drops the template's copyright when the app has none", async () => {
    const fake = project();
    await buildApp(fake);
    expect(text(fake, "Contents/Info.plist")).not.toContain("NSHumanReadableCopyright");
  });

  it("names the app's folder without the characters a path can't hold", async () => {
    const fake = project({}, { app: { ...DEFAULTS, name: "A/B: C\\D" } });
    expect((await buildApp(fake)).out.at(-1)).toBe("notcho build --app: wrote dist/A-B- C-D.app");
    expect(fake.ports.readText(at("dist/A-B- C-D.app/Contents/Info.plist"))).toContain("<string>A/B: C\\D</string>");
  });

  it("replaces an app it wrote before, leaving nothing of the old one", async () => {
    const fake = project({ "dist/Focus.app/Contents/Resources/old.txt": "old" });
    expect((await buildApp(fake)).out.at(-1)).toBe("notcho build --app: replaced dist/Focus.app");
    expect(fake.files.has(join(APP, "Contents", "Resources", "old.txt"))).toBe(false);
  });

  it("stops at a build or pack that fails, before fetching the template", async () => {
    const fake = project({}, { buildFails: true });
    expect((await buildApp(fake)).code).toBe(EXIT.failure);
    expect(fake.runs.some((call) => call.args[0] === "app-info")).toBe(false);
    expect(fake.files.has(APP)).toBe(false);
  });

  it("needs the native notcho, where the app's defaults come from", async () => {
    const fake = project({}, { native: false });
    const { code, err } = await buildApp(fake);
    expect(code).toBe(EXIT.failure);
    expect(err.at(-1)).toBe(
      "notcho build --app: the app's fields come from the native notcho: @notcho/cli-darwin-arm64 isn't installed: " +
        "reinstall @notcho/cli with its optional dependencies (not --omit=optional or --no-optional)",
    );
  });

  it("says why the native notcho can't read the manifest", async () => {
    const fake = project({}, { appInfo: { code: 1, stderr: "notcho: notcho.json: app.name: a name is 1 to 40 characters\n" } });
    const { code, err } = await buildApp(fake);
    expect(code).toBe(EXIT.failure);
    expect(err).toEqual(["notcho build --app: notcho.json: app.name: a name is 1 to 40 characters"]);
  });

  it("says why it has no template", async () => {
    const fake = project({}, { env: { NOTCHO_APP_TEMPLATE: join("/", "nowhere") } });
    const { code, err } = await buildApp(fake);
    expect(code).toBe(EXIT.failure);
    expect(err).toEqual([
      `notcho build --app: NOTCHO_APP_TEMPLATE: ${join("/", "nowhere")} is the template of notcho (no version); this notcho is 1.2.3`,
    ]);
  });

  it.each(["linux", "win32"] as const)("assembles but doesn't sign on %s, and says so", async (platform) => {
    const fake = project({}, { platform });
    const { code, out } = await buildApp(fake);
    expect(code).toBe(EXIT.ok);
    expect(out.slice(-2)).toEqual([
      "notcho build --app: not signed: codesign runs on macOS only, so sign dist/Focus.app on a Mac before it runs",
      "notcho build --app: wrote dist/Focus.app",
    ]);
    expect(fake.runs.some((call) => call.command === "codesign")).toBe(false);
  });

  it("fails when codesign does", async () => {
    const fake = project({}, { codesign: { code: 1, stderr: "dist/Focus.app: bundle format unrecognized\n" } });
    const { code, err } = await buildApp(fake);
    expect(code).toBe(EXIT.failure);
    expect(err).toEqual(["notcho build --app: codesign failed: dist/Focus.app: bundle format unrecognized"]);
  });

  it("doesn't take --json", async () => {
    const fake = project();
    expect(await buildApp(fake, ["--app", "--json"])).toEqual({
      code: EXIT.usage,
      out: [],
      err: ["notcho build: --app doesn't print JSON: leave out --json"],
    });
  });
});

describe("the app's pieces", () => {
  it("wraps a PNG as the 1024 px (ic10) image of an .icns", () => {
    expect([...icns(new Uint8Array([1, 2, 3]))]).toEqual([
      0x69, 0x63, 0x6e, 0x73, 0, 0, 0, 19, 0x69, 0x63, 0x31, 0x30, 0, 0, 0, 11, 1, 2, 3,
    ]);
  });

  it("sets each string key of an XML Info.plist once, and leaves other values be", () => {
    const plist = infoPlist(PLIST, { ...DEFAULTS, name: "Ünïcode" });
    expect(plist.match(/<key>CFBundleName<\/key>/g)).toHaveLength(1);
    expect(plist).toContain("<key>CFBundleName</key>\n\t<string>Ünïcode</string>");
    expect(plist).toContain("<key>LSUIElement</key>\n\t<true/>");
    expect(plist.endsWith("</dict>\n</plist>\n")).toBe(true);
  });

  it("ships the placeholder icon in @notcho/cli: a square PNG of 1024 px", () => {
    const png = readFileSync(PLACEHOLDER_ICON);
    expect([...png.subarray(0, 8)]).toEqual([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    expect([png.readUInt32BE(16), png.readUInt32BE(20)]).toEqual([1024, 1024]);
    const { files } = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8")) as { files: string[] };
    expect(files).toContain("assets");
    expect(PLACEHOLDER_ICON).toBe(fileURLToPath(new URL("../assets/app-icon.png", import.meta.url)));
  });
});
