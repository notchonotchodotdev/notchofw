import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { unzipSync } from "fflate";
import { describe, expect, it, vi } from "vitest";
import { buildCommand } from "../src/build.ts";
import { EXIT } from "../src/cli.ts";
import { devCommand } from "../src/dev.ts";
import type { EntryKind } from "../src/ports.ts";
import { type AppInfo, icns, infoPlist, PLACEHOLDER_ICON, RETRY_MS, withApp } from "../src/standalone.ts";
import { type FakeSocket, fakePorts, TEMP } from "./fakes.ts";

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
const IDENTITY = "Developer ID Application: Ann Example (AB12CD34EF)";
const IDENTITIES = `  1) 0123456789ABCDEF0123456789ABCDEF01234567 "Apple Development: Ann Example (ZZ99ZZ99ZZ)"
  2) 89ABCDEF0123456789ABCDEF0123456789ABCDEF "${IDENTITY}"
     2 valid identities found
`;
const SIGNATURE = "7cLALFUHSwvEJWSkV8aMreoBe4fhRa4FncC5NoThKxwThL6FDR7hTiPJh1fo2uagnPogisnQsgFgq6mGkt2RBw==";
const SIGNED = `sparkle:edSignature="${SIGNATURE}" length="1623481"\n`;
const SUBMISSION = "2efe2717-52ef-43a5-96dc-0797e4ca1041";
const ACCEPTED = JSON.stringify({ id: SUBMISSION, status: "Accepted", message: "Processing complete" });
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
  updates: null,
};
const FEED = "https://example.com/focus/appcast.xml";
const PUBLIC_KEY = "J9Hb4hMebM/q1U9sSv22uRo2sfvDzOIi+QXQH9+th2U=";
const UPDATING: AppInfo = { ...DEFAULTS, updates: { feedUrl: FEED, publicKey: PUBLIC_KEY } };
const ENTITLEMENTS = `<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
\t<key>com.apple.security.app-sandbox</key>
\t<true/>
</dict>
</plist>
`;
const SPARKLE = "notcho.app/Contents/Frameworks/Sparkle.framework";
/** Sparkle.framework as the template holds it: its files, and its symlinks in SYMLINKS. */
const SPARKLE_FILES = {
  [`${SPARKLE}/Versions/B/Sparkle`]: "framework",
  [`${SPARKLE}/Versions/B/Autoupdate`]: "autoupdate",
  SYMLINKS: `${SPARKLE}/Sparkle\tVersions/Current/Sparkle\n${SPARKLE}/Versions/Current\tB\n`,
};

/** A template at the CLI's version, its checksums right (the template's own tests cover them), with `extra` files. */
function template(extra: Record<string, string> = {}): Record<string, string> {
  const files: Record<string, string> = {
    "notcho.app/Contents/Info.plist": PLIST,
    "notcho.app/Contents/MacOS/notcho": "binary",
    "notcho.app/Contents/Resources/Assets.car": "assets",
    "notcho.entitlements": ENTITLEMENTS,
    ...extra,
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
  /** What `security find-identity` prints. */
  identities?: Partial<{ code: number; stdout: string; stderr: string }>;
  hdiutil?: { code: number; stderr: string };
  ditto?: { code: number; stderr: string };
  submit?: Partial<{ code: number; stdout: string; stderr: string }>;
  log?: Partial<{ code: number; stdout: string; stderr: string }>;
  staple?: Partial<{ code: number; stdout: string; stderr: string }>;
  buildFails?: boolean;
  env?: Record<string, string>;
  open?: { code: number; stderr: string };
  /** Whether a WebSocket to the app opens; the default opens every one. */
  connect?: (url: string) => boolean;
  /** Files the template has besides notcho's own, such as SPARKLE_FILES. */
  template?: Record<string, string>;
  signUpdate?: Partial<{ code: number; stdout: string; stderr: string }>;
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
      ...template(options.template),
      [PLACEHOLDER_ICON]: PLACEHOLDER,
    },
    kinds: Object.fromEntries(Object.entries(kinds).map(([name, kind]) => [at(name), kind])),
    ...(options.connect && { connect: options.connect }),
    run: (call) => {
      if (call.command === "codesign") return options.codesign;
      if (call.command === "open") return options.open;
      if (call.command === "security") return options.identities ?? { stdout: IDENTITIES };
      if (call.command === "hdiutil") return options.hdiutil;
      if (call.command === "ditto") return options.ditto;
      if (call.command === "xcrun" && call.args[1] === "submit") return options.submit ?? { stdout: ACCEPTED };
      if (call.command === "xcrun" && call.args[1] === "log") return options.log;
      if (call.command === "xcrun") return options.staple;
      if (call.command === "sign_update") return options.signUpdate ?? { stdout: SIGNED };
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

async function buildApp(fake: ReturnType<typeof project>, flags = ["--app"], values: Record<string, string> = {}) {
  const code = await withApp(buildCommand(fake.ports), fake.ports).run({
    project: root,
    projects: [root],
    flags: new Set(flags),
    operands: [],
    ...(Object.keys(values).length > 0 && { values: new Map(Object.entries(values)) }),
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
    expect(command.flags["--appcast"]).toBeDefined();
    expect(await buildApp(fake, [])).toEqual({ code: EXIT.ok, out: PACKED.slice(0, 2), err: [] });
    expect(fake.files.has(APP)).toBe(false);
    expect((await buildApp(project(), ["--json"])).code).toBe(EXIT.ok);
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
      args: ["--force", "--sign", "-", "--entitlements", join(TEMPLATE, "notcho.entitlements"), APP],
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

  it("names the app's folder without the characters Windows refuses in a file name", async () => {
    const fake = project({}, { app: { ...DEFAULTS, name: 'a<b>c"d|e?f*g\u0007' } });
    expect((await buildApp(fake)).out.at(-1)).toBe("notcho build --app: wrote dist/a-b-c-d-e-f-g-.app");
  });

  it.each(["CON", "nul.app", "Com1", "Focus.", "Focus "])("refuses an app name, %j, that can't name a folder on Windows", async (name) => {
    const fake = project({}, { app: { ...DEFAULTS, name } });
    const { code, err } = await buildApp(fake);
    expect(code).toBe(EXIT.failure);
    expect(err).toEqual([
      `notcho build --app: the app can't be named ${JSON.stringify(name)}: a reserved file name on Windows; set another app.name in notcho.json`,
    ]);
    expect([...fake.files.keys()].some((path) => path.startsWith(at("dist/")) && path.includes(".app"))).toBe(false);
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

  it("writes the app's update feed into its Info.plist, and signs it with the entitlements Sparkle's installer needs", async () => {
    const fake = project({}, { app: UPDATING });
    let signedWith: string | undefined;
    const run = fake.ports.run;
    fake.ports.run = (command, args, cwd) => {
      if (command === "codesign") signedWith = fake.ports.readText(args.at(-2) as string);
      return run(command, args, cwd);
    };
    expect((await buildApp(fake)).code).toBe(EXIT.ok);
    expect(text(fake, "Contents/Info.plist")).toContain(
      `\t<key>SUFeedURL</key>\n\t<string>${FEED}</string>\n\t<key>SUPublicEDKey</key>\n\t<string>${PUBLIC_KEY}</string>\n` +
        "\t<key>SUEnableInstallerLauncherService</key>\n\t<true/>\n</dict>",
    );
    const entitlements = join(TEMP, "notcho-entitlements-2", "notcho.entitlements");
    expect(fake.runs.at(-1)?.args).toEqual(["--force", "--sign", "-", "--entitlements", entitlements, APP]);
    expect(signedWith).toBe(`<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
\t<key>com.apple.security.app-sandbox</key>
\t<true/>
\t<key>com.apple.security.temporary-exception.mach-lookup.global-name</key>
\t<array>
\t\t<string>com.example.focus-spks</string>
\t\t<string>com.example.focus-spki</string>
\t</array>
</dict>
</plist>
`);
    expect(fake.removed).toContain(join(TEMP, "notcho-entitlements-2"));
    expect(JSON.parse(text(fake, "Contents/Resources/notcho-app.json") as string).app).toEqual(UPDATING);
  });

  it("leaves the update keys out of an app without app.updates", async () => {
    const fake = project();
    await buildApp(fake);
    expect(text(fake, "Contents/Info.plist")).not.toMatch(/SUFeedURL|SUPublicEDKey|SUEnableInstallerLauncherService/);
    expect(fake.temps.filter((dir) => dir.includes("entitlements"))).toEqual([]);
  });

  it.each(["linux", "win32"] as const)("writes the feed on %s too, but no entitlements, which only a Mac signs with", async (platform) => {
    const fake = project({}, { platform, app: UPDATING });
    expect((await buildApp(fake)).code).toBe(EXIT.ok);
    expect(text(fake, "Contents/Info.plist")).toContain("<key>SUFeedURL</key>");
    expect(fake.temps.filter((dir) => dir.includes("entitlements"))).toEqual([]);
  });

  it("removes the entitlements' folder when the signature fails", async () => {
    const fake = project({}, { app: UPDATING, codesign: { code: 1, stderr: "no\n" } });
    expect((await buildApp(fake)).code).toBe(EXIT.failure);
    expect(fake.removed).toContain(join(TEMP, "notcho-entitlements-2"));
  });

  it("makes the template's symlinks in the app (Sparkle.framework's), which npm can't pack", async () => {
    const fake = project({}, { template: SPARKLE_FILES });
    expect((await buildApp(fake)).code).toBe(EXIT.ok);
    const framework = join(APP, "Contents", "Frameworks", "Sparkle.framework");
    expect(fake.links).toEqual([
      ["Versions/Current/Sparkle", join(framework, "Sparkle")],
      ["B", join(framework, "Versions", "Current")],
    ]);
    expect(text(fake, "Contents/Frameworks/Sparkle.framework/Versions/B/Sparkle")).toBe("framework");
    // Ad hoc, without the hardened runtime, which would load no framework of an ad hoc app: Sparkle keeps its signature.
    expect(fake.runs.filter((call) => call.command === "codesign").map((call) => call.args)).toEqual([
      ["--force", "--sign", "-", "--entitlements", join(TEMPLATE, "notcho.entitlements"), APP],
    ]);
  });

  it("fails without an app when a symlink can't be made", async () => {
    const fake = project({}, { template: SPARKLE_FILES, platform: "win32" });
    fake.ports.link = () => {
      throw new Error("EPERM: operation not permitted, symlink");
    };
    expect(await buildApp(fake)).toEqual({
      code: EXIT.failure,
      out: PACKED,
      err: [
        "notcho build --app: couldn't make the symlink dist/Focus.app/Contents/Frameworks/Sparkle.framework/Sparkle that the " +
          "template's SYMLINKS lists (EPERM: operation not permitted, symlink); on Windows, turn on Developer Mode, which allows symlinks",
      ],
    });
    expect(fake.files.has(join(APP, "Contents", "MacOS", "notcho"))).toBe(false);
  });

  it("refuses a template whose SYMLINKS points out of the app", async () => {
    const fake = project({}, { template: { SYMLINKS: "notcho.app/Contents/x\t../../../secret\n" } });
    expect(await buildApp(fake)).toEqual({
      code: EXIT.failure,
      out: PACKED,
      err: [
        'notcho build --app: SYMLINKS has a line that isn\'t "<link in notcho.app>\\t<target in notcho.app>": notcho.app/Contents/x\t../../../secret',
      ],
    });
    expect(fake.files.has(APP)).toBe(false);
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

/** The external attributes of `name` in `zip`'s central directory, whose top 16 bits hold a Unix file mode. */
function zipAttrs(zip: Uint8Array, name: string): number | undefined {
  const view = new DataView(zip.buffer, zip.byteOffset, zip.byteLength);
  for (let at = 0; at + 46 <= zip.length; at++) {
    if (view.getUint32(at, true) !== 0x02014b50) continue;
    const length = view.getUint16(at + 28, true);
    if (new TextDecoder().decode(zip.subarray(at + 46, at + 46 + length)) === name) return view.getUint32(at + 38, true);
  }
  return undefined;
}

describe("notcho build --app --os windows and linux (spec §15.8, §18)", () => {
  /** The Windows and Linux templates' folders, beside the macOS template's notcho.app. */
  const HOSTS = { "notcho/notcho.exe": "windows binary", "notcho/notcho.pdb": "symbols" };
  const LINUX = { "notcho/notcho": "linux binary" };
  const host = (options: Options = {}) => project({}, { ...options, template: HOSTS });
  const CONFIG = { plugin: `Plugins/${PACKAGE}`, app: DEFAULTS };

  it("declares --os", () => {
    const fake = project();
    expect(withApp(buildCommand(fake.ports), fake.ports).flags["--os <os>"]).toBe(
      "the OS --app makes the app for: macos (the default), windows or linux, as a folder with the executable, zipped",
    );
  });

  it("makes a Windows app on any OS: the executable named for the app, its config, plugin and icon, zipped", async () => {
    const fake = host({ platform: "linux" });
    expect(await buildApp(fake, ["--app"], { "--os": "windows" })).toEqual({
      code: EXIT.ok,
      out: [
        ...PACKED,
        "notcho build --app: not signed: sign Focus.exe with your Authenticode certificate before you ship it",
        "notcho build --app: wrote dist/Focus-windows and dist/Focus-windows.zip",
      ],
      err: [],
    });
    const folder = at("dist/Focus-windows");
    expect(fake.ports.readText(join(folder, "Focus.exe"))).toBe("windows binary");
    expect(fake.files.has(join(folder, "notcho.exe"))).toBe(false);
    expect(fake.ports.readText(join(folder, "notcho.pdb"))).toBe("symbols");
    expect(JSON.parse(fake.ports.readText(join(folder, "notcho-app.json")) as string)).toEqual(CONFIG);
    expect(fake.files.get(join(folder, "Plugins", PACKAGE))).toEqual(fake.files.get(at(PACKAGE)));
    expect(fake.files.get(join(folder, "icon.png"))).toEqual(PLACEHOLDER);
    const zip = fake.files.get(at("dist/Focus-windows.zip")) as Uint8Array;
    const unzipped = unzipSync(zip);
    expect(Object.keys(unzipped).sort()).toEqual(
      ["Focus/Focus.exe", `Focus/Plugins/${PACKAGE}`, "Focus/icon.png", "Focus/notcho-app.json", "Focus/notcho.pdb"].sort(),
    );
    expect(new TextDecoder().decode(unzipped["Focus/Focus.exe"])).toBe("windows binary");
    expect((zipAttrs(zip, "Focus/Focus.exe") as number) >>> 16, "Windows has no executable bit").toBe(0o100644);
    expect(fake.runs.some((call) => call.command === "codesign")).toBe(false);
  });

  it("makes a Linux app whose executable keeps its executable bit in the zip", async () => {
    const fake = project({}, { template: LINUX });
    const { code, out } = await buildApp(fake, ["--app"], { "--os": "linux" });
    expect(code).toBe(EXIT.ok);
    expect(out).toEqual([...PACKED, "notcho build --app: wrote dist/Focus-linux and dist/Focus-linux.zip"]);
    expect(fake.ports.readText(at("dist/Focus-linux/Focus"))).toBe("linux binary");
    const zip = fake.files.get(at("dist/Focus-linux.zip")) as Uint8Array;
    expect((zipAttrs(zip, "Focus/Focus") as number) >>> 16).toBe(0o100755);
    expect((zipAttrs(zip, "Focus/notcho-app.json") as number) >>> 16).toBe(0o100644);
  });

  it("keeps the executable of an app named notcho as it is, in any case", async () => {
    const fake = project({}, { template: HOSTS, app: { ...DEFAULTS, name: "NOTCHO" } });
    expect((await buildApp(fake, ["--app"], { "--os": "windows" })).code).toBe(EXIT.ok);
    expect(fake.ports.readText(at("dist/NOTCHO-windows/notcho.exe"))).toBe("windows binary");
    expect(Object.keys(unzipSync(fake.files.get(at("dist/NOTCHO-windows.zip")) as Uint8Array))).toContain("NOTCHO/notcho.exe");
  });

  it("keeps the executable bit of a Linux app named notcho", async () => {
    const fake = project({}, { template: LINUX, app: { ...DEFAULTS, name: "notcho" } });
    expect((await buildApp(fake, ["--app"], { "--os": "linux" })).code).toBe(EXIT.ok);
    const zip = fake.files.get(at("dist/notcho-linux.zip")) as Uint8Array;
    expect((zipAttrs(zip, "notcho/notcho") as number) >>> 16).toBe(0o100755);
  });

  it.each([[{ "dist/Focus-windows/old.txt": "old" }], [{ "dist/Focus-windows.zip": "old" }]])(
    "replaces a folder or zip it wrote before: %j",
    async (old) => {
      const fake = project(old, { template: HOSTS });
      const { out } = await buildApp(fake, ["--app"], { "--os": "windows" });
      expect(out.at(-1)).toBe("notcho build --app: replaced dist/Focus-windows and dist/Focus-windows.zip");
      expect(fake.files.has(at("dist/Focus-windows/old.txt"))).toBe(false);
      expect(Object.keys(unzipSync(fake.files.get(at("dist/Focus-windows.zip")) as Uint8Array))).toContain("Focus/Focus.exe");
    },
  );

  it("needs the OS's own template", async () => {
    const fake = project();
    const { code, err } = await buildApp(fake, ["--app"], { "--os": "linux" });
    expect(code).toBe(EXIT.failure);
    expect(err).toEqual(["notcho build --app: NOTCHO_APP_TEMPLATE: SHA256SUMS doesn't list notcho/notcho"]);
    expect(fake.files.has(at("dist/Focus-linux"))).toBe(false);
  });

  it("stops at a build that fails, before the template", async () => {
    const fake = host({ buildFails: true });
    expect((await buildApp(fake, ["--app"], { "--os": "windows" })).code).toBe(EXIT.failure);
    expect(fake.files.has(at("dist/Focus-windows"))).toBe(false);
  });

  it("refuses an OS it doesn't know, --os without --app, and the macOS-only flags with another OS", async () => {
    const usage = async (flags: string[], values: Record<string, string>) => {
      const fake = host();
      const result = await buildApp(fake, flags, values);
      expect(result.code).toBe(EXIT.usage);
      return result.err;
    };
    expect(await usage(["--app"], { "--os": "android" })).toEqual(["notcho build: --os is macos, windows or linux, not android"]);
    expect(await usage([], { "--os": "linux" })).toEqual(["notcho build: --os is for --app: add --app"]);
    expect(await usage(["--app", "--dmg"], { "--os": "windows" })).toEqual([
      "notcho build: --dmg is for a macOS app: leave it out with --os windows",
    ]);
    expect(await usage(["--app"], { "--os": "linux", "--sign": IDENTITY })).toEqual([
      "notcho build: --sign is for a macOS app: leave it out with --os linux",
    ]);
  });

  it("makes the macOS app with --os macos, as without it", async () => {
    const fake = project();
    expect((await buildApp(fake, ["--app"], { "--os": "macos" })).out.at(-1)).toBe("notcho build --app: wrote dist/Focus.app");
  });
});

describe("notcho build --app --sign, --notarize and --dmg (spec §18)", () => {
  const KEY = at("keys/AuthKey_ABC.p8");
  const NOTARY = { "--key-id": "ABC123DEFG", "--issuer": "69a6de7e-1111-2222-3333-444455556666", "--key": "keys/AuthKey_ABC.p8" };
  const AUTH = ["--key", KEY, "--key-id", NOTARY["--key-id"], "--issuer", NOTARY["--issuer"]];
  const DMG = at("dist/Focus.dmg");
  const calls = (fake: ReturnType<typeof project>) =>
    fake.runs
      .filter((call) => ["security", "codesign", "hdiutil", "ditto", "xcrun"].includes(call.command))
      .map((call) => [call.command, ...call.args]);
  const keyed = (files: Record<string, string | Uint8Array> = {}) => ({ "keys/AuthKey_ABC.p8": "-----BEGIN PRIVATE KEY-----", ...files });

  it("declares the flags", () => {
    const flags = withApp(buildCommand(project().ports), project().ports).flags;
    expect(Object.keys(flags)).toEqual(
      expect.arrayContaining(["--sign <identity>", "--notarize", "--key-id <id>", "--issuer <uuid>", "--key <path>", "--dmg"]),
    );
  });

  it("signs with the Developer ID identity, the hardened runtime and a secure timestamp", async () => {
    const fake = project();
    expect(await buildApp(fake, ["--app"], { "--sign": IDENTITY })).toEqual({
      code: EXIT.ok,
      out: [...PACKED, `notcho build --app: signed dist/Focus.app as "${IDENTITY}"`, "notcho build --app: wrote dist/Focus.app"],
      err: [],
    });
    expect(calls(fake)).toEqual([
      ["security", "find-identity", "-v", "-p", "codesigning"],
      [
        "codesign",
        "--force",
        "--sign",
        IDENTITY,
        "--options",
        "runtime",
        "--timestamp",
        "--entitlements",
        join(TEMPLATE, "notcho.entitlements"),
        APP,
      ],
    ]);
  });

  it("signs Sparkle's code inside out with the identity, each apart, before the app", async () => {
    const fake = project({}, { template: SPARKLE_FILES });
    expect((await buildApp(fake, ["--app"], { "--sign": IDENTITY })).code).toBe(EXIT.ok);
    const framework = join(APP, "Contents", "Frameworks", "Sparkle.framework");
    const runtime = ["codesign", "--force", "--sign", IDENTITY, "--options", "runtime", "--timestamp"];
    expect(calls(fake).slice(1)).toEqual([
      [...runtime, join(framework, "Versions", "B", "XPCServices", "Installer.xpc")],
      [...runtime, "--preserve-metadata=entitlements", join(framework, "Versions", "B", "XPCServices", "Downloader.xpc")],
      [...runtime, join(framework, "Versions", "B", "Autoupdate")],
      [...runtime, join(framework, "Versions", "B", "Updater.app")],
      [...runtime, framework],
      [...runtime, "--entitlements", join(TEMPLATE, "notcho.entitlements"), APP],
    ]);
  });

  it("stops at the first of Sparkle's signatures that fails", async () => {
    const fake = project({}, { template: SPARKLE_FILES, codesign: { code: 1, stderr: "Installer.xpc: no identity\n" } });
    expect((await buildApp(fake, ["--app"], { "--sign": IDENTITY })).err).toEqual([
      "notcho build --app: codesign failed: Installer.xpc: no identity",
    ]);
    expect(calls(fake).filter((call) => call[0] === "codesign")).toHaveLength(1);
  });

  it("finds the identity by its SHA-1 hash too, and past the ninth", async () => {
    expect((await buildApp(project(), ["--app"], { "--sign": "89ABCDEF0123456789ABCDEF0123456789ABCDEF" })).code).toBe(EXIT.ok);
    const tenth = { identities: { stdout: `${IDENTITIES}  10) FFFF "Developer ID Application: Tenth (T10)"\n` } };
    expect((await buildApp(project({}, tenth), ["--app"], { "--sign": "Tenth" })).code).toBe(EXIT.ok);
  });

  it("fails before building when the identity isn't in the keychain", async () => {
    const fake = project();
    expect(await buildApp(fake, ["--app"], { "--sign": "Developer ID Application: Nobody" })).toEqual({
      code: EXIT.failure,
      out: [],
      err: [
        'notcho build --app: no valid signing identity "Developer ID Application: Nobody" in your keychain; ' +
          "security find-identity -v -p codesigning lists yours (a Developer ID Application certificate comes from developer.apple.com/account)",
      ],
    });
    expect(fake.files.has(APP)).toBe(false);
  });

  it("doesn't take the count line of find-identity for an identity", async () => {
    const fake = project();
    expect((await buildApp(fake, ["--app"], { "--sign": "valid identities" })).code).toBe(EXIT.failure);
  });

  it("says why it can't list the keychain's identities", async () => {
    const fake = project({}, { identities: { code: 1, stderr: "security: SecKeychainSearchCopyNext: denied\n" } });
    expect((await buildApp(fake, ["--app"], { "--sign": IDENTITY })).err).toEqual([
      "notcho build --app: couldn't list your signing identities: security: SecKeychainSearchCopyNext: denied",
    ]);
  });

  it("fails when codesign can't sign with the identity", async () => {
    const fake = project({}, { codesign: { code: 1, stderr: "Focus.app: The timestamp service is not available.\n" } });
    expect((await buildApp(fake, ["--app"], { "--sign": IDENTITY })).err).toEqual([
      "notcho build --app: codesign failed: Focus.app: The timestamp service is not available.",
    ]);
  });

  it("puts the app in a DMG, signed with the identity", async () => {
    const fake = project();
    const { code, out } = await buildApp(fake, ["--app", "--dmg"], { "--sign": IDENTITY });
    expect(code).toBe(EXIT.ok);
    expect(out.slice(-2)).toEqual(["notcho build --app: wrote dist/Focus.app", "notcho build --app: wrote dist/Focus.dmg"]);
    expect(calls(fake).slice(2)).toEqual([
      ["hdiutil", "create", "-quiet", "-ov", "-volname", "Focus", "-srcfolder", APP, "-fs", "HFS+", "-format", "UDZO", DMG],
      ["codesign", "--force", "--sign", IDENTITY, "--timestamp", DMG],
    ]);
  });

  it("makes an unsigned DMG of an ad hoc app", async () => {
    const fake = project({}, { app: { ...DEFAULTS, name: "A/B" } });
    expect((await buildApp(fake, ["--app", "--dmg"])).out.at(-1)).toBe("notcho build --app: wrote dist/A-B.dmg");
    expect(calls(fake).map((call) => call[0])).toEqual(["codesign", "hdiutil"]);
    expect(calls(fake)[1]).toContain("A-B");
  });

  it("fails when hdiutil does", async () => {
    const fake = project({}, { hdiutil: { code: 1, stderr: "hdiutil: create failed - No space left on device\n" } });
    expect(await buildApp(fake, ["--app", "--dmg"])).toEqual({
      code: EXIT.failure,
      out: [...PACKED, "notcho build --app: wrote dist/Focus.app"],
      err: ["notcho build --app: hdiutil couldn't make dist/Focus.dmg: hdiutil: create failed - No space left on device"],
    });
  });

  it("fails when the DMG's signature does", async () => {
    let signs = 0;
    const fake = project({}, {});
    const run = fake.ports.run;
    fake.ports.run = (command, args, cwd) => {
      if (command === "codesign" && ++signs === 2) return Promise.resolve({ code: 1, stdout: "", stderr: "Focus.dmg: no identity\n" });
      return run(command, args, cwd);
    };
    const { code, out, err } = await buildApp(fake, ["--app", "--dmg"], { "--sign": IDENTITY });
    expect([code, out.at(-1), err]).toEqual([
      EXIT.failure,
      "notcho build --app: wrote dist/Focus.app",
      ["notcho build --app: codesign failed: Focus.dmg: no identity"],
    ]);
  });

  it("notarizes the DMG with the API key, waits, and staples the ticket", async () => {
    const fake = project(keyed());
    const { code, out } = await buildApp(fake, ["--app", "--dmg", "--notarize"], { "--sign": IDENTITY, ...NOTARY });
    expect(code).toBe(EXIT.ok);
    expect(out.slice(-3)).toEqual([
      "notcho build --app: wrote dist/Focus.dmg",
      "notcho build --app: notarizing dist/Focus.dmg with Apple, which takes a few minutes",
      "notcho build --app: notarized dist/Focus.dmg and stapled its ticket",
    ]);
    expect(calls(fake).slice(-2)).toEqual([
      ["xcrun", "notarytool", "submit", DMG, ...AUTH, "--wait", "--output-format", "json"],
      ["xcrun", "stapler", "staple", DMG],
    ]);
  });

  it("takes an absolute --key path as it is", async () => {
    const fake = project(keyed());
    const { code } = await buildApp(fake, ["--app", "--dmg", "--notarize"], { "--sign": IDENTITY, ...NOTARY, "--key": KEY });
    expect(code).toBe(EXIT.ok);
    expect(calls(fake).at(-2)).toEqual(["xcrun", "notarytool", "submit", DMG, ...AUTH, "--wait", "--output-format", "json"]);
  });

  it("notarizes the app alone as a zip, then staples the app, and deletes the zip", async () => {
    const fake = project(keyed());
    const { code, out } = await buildApp(fake, ["--app", "--notarize"], { "--sign": IDENTITY, ...NOTARY });
    expect(code).toBe(EXIT.ok);
    expect(out.at(-1)).toBe("notcho build --app: notarized dist/Focus.app and stapled its ticket");
    const zip = join(TEMP, "notcho-notarize-2", "Focus.zip");
    expect(calls(fake).slice(-3)).toEqual([
      ["ditto", "-c", "-k", "--keepParent", APP, zip],
      ["xcrun", "notarytool", "submit", zip, ...AUTH, "--wait", "--output-format", "json"],
      ["xcrun", "stapler", "staple", APP],
    ]);
    expect(fake.removed).toContain(join(TEMP, "notcho-notarize-2"));
  });

  it("fails when the zip can't be made", async () => {
    const fake = project(keyed(), { ditto: { code: 1, stderr: "ditto: Couldn't read\n" } });
    expect((await buildApp(fake, ["--app", "--notarize"], { "--sign": IDENTITY, ...NOTARY })).err).toEqual([
      "notcho build --app: ditto couldn't zip dist/Focus.app for notarization: ditto: Couldn't read",
    ]);
    expect(fake.runs.some((call) => call.args[1] === "submit")).toBe(false);
    expect(fake.removed).toContain(join(TEMP, "notcho-notarize-2"));
  });

  it("prints Apple's log when notarization is refused", async () => {
    const log = '{ "status": "Invalid", "issues": [{ "message": "The executable does not have the hardened runtime enabled." }] }\n';
    const fake = project(keyed(), {
      submit: { code: 0, stdout: JSON.stringify({ id: SUBMISSION, status: "Invalid", message: "Processing complete" }) },
      log: { stdout: log },
    });
    expect(await buildApp(fake, ["--app", "--dmg", "--notarize"], { "--sign": IDENTITY, ...NOTARY })).toMatchObject({
      code: EXIT.failure,
      err: [`notcho build --app: notarization failed (Invalid, submission ${SUBMISSION}); Apple's log:`, log.trim()],
    });
    expect(calls(fake).at(-1)).toEqual(["xcrun", "notarytool", "log", SUBMISSION, ...AUTH]);
    expect(fake.runs.some((call) => call.args[0] === "stapler")).toBe(false);
  });

  it("says when Apple's log can't be fetched either", async () => {
    const fake = project(keyed(), {
      submit: { code: 1, stdout: JSON.stringify({ id: SUBMISSION, status: "Rejected" }) },
      log: { code: 1, stderr: "Error: HTTP 500\n" },
    });
    expect((await buildApp(fake, ["--app", "--notarize"], { "--sign": IDENTITY, ...NOTARY })).err).toEqual([
      `notcho build --app: notarization failed (Rejected, submission ${SUBMISSION}); its log couldn't be fetched: Error: HTTP 500`,
    ]);
  });

  it("says why notarytool couldn't submit at all, such as a wrong key", async () => {
    const fake = project(keyed(), { submit: { code: 69, stdout: "", stderr: "Error: HTTP status code: 401. Unable to authenticate.\n" } });
    expect((await buildApp(fake, ["--app", "--notarize"], { "--sign": IDENTITY, ...NOTARY })).err).toEqual([
      "notcho build --app: notarytool couldn't submit dist/Focus.app: Error: HTTP status code: 401. Unable to authenticate.",
    ]);
  });

  it("fails when stapling does", async () => {
    const fake = project(keyed(), {
      staple: { code: 65, stdout: "Processing: Focus.dmg\n", stderr: "The staple and validate action failed! Error 68.\n" },
    });
    expect((await buildApp(fake, ["--app", "--dmg", "--notarize"], { "--sign": IDENTITY, ...NOTARY })).err).toEqual([
      "notcho build --app: stapler couldn't staple dist/Focus.dmg: The staple and validate action failed! Error 68.",
    ]);
  });

  it("fails before building when the API key file isn't there", async () => {
    const fake = project();
    expect(await buildApp(fake, ["--app", "--notarize"], { "--sign": IDENTITY, ...NOTARY })).toEqual({
      code: EXIT.failure,
      out: [],
      err: [`notcho build --app: --key: ${KEY} isn't there`],
    });
  });

  const APPCAST = at("dist/appcast.xml");
  const DOWNLOAD = "https://example.com/focus/Focus%20Timer.dmg";

  it("writes the update feed for the DMG, signed by sign_update with the key in the keychain, after notarizing", async () => {
    const app = { ...UPDATING, name: "Focus Timer", version: "1.4.0", minimumSystemVersion: "15.0" };
    const fake = project(keyed(), { app });
    const { code, out } = await buildApp(fake, ["--app", "--dmg", "--notarize", "--appcast"], { "--sign": IDENTITY, ...NOTARY });
    expect(code).toBe(EXIT.ok);
    const dmg = at("dist/Focus Timer.dmg");
    expect(fake.runs.slice(-2).map((call) => [call.command, ...call.args])).toEqual([
      ["xcrun", "stapler", "staple", dmg],
      ["sign_update", dmg],
    ]);
    expect(out.at(-1)).toBe(
      `notcho build --app: wrote dist/appcast.xml: upload it to ${FEED}, and Focus Timer.dmg beside it, to ${DOWNLOAD}`,
    );
    expect(fake.ports.readText(APPCAST)).toBe(`<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
  <channel>
    <title>Focus Timer</title>
    <item>
      <title>Focus Timer 1.4.0</title>
      <sparkle:version>1.4.0</sparkle:version>
      <sparkle:shortVersionString>1.4.0</sparkle:shortVersionString>
      <sparkle:minimumSystemVersion>15.0</sparkle:minimumSystemVersion>
      <enclosure url="${DOWNLOAD}" length="1623481" type="application/octet-stream" sparkle:edSignature="${SIGNATURE}"/>
    </item>
  </channel>
</rss>
`);
  });

  it("escapes the app's name in the feed, and signs an ad hoc DMG too", async () => {
    const fake = project({}, { app: { ...UPDATING, name: 'Ann & Bo\'s "<Timer>"' } });
    expect((await buildApp(fake, ["--app", "--dmg", "--appcast"])).code).toBe(EXIT.ok);
    expect(fake.ports.readText(APPCAST)).toContain("<title>Ann &amp; Bo's &quot;&lt;Timer&gt;&quot;</title>");
    expect(fake.ports.readText(APPCAST)).toContain('url="https://example.com/focus/Ann%20%26%20Bo\'s%20--Timer--.dmg"');
  });

  it("needs app.updates for --appcast, and says so before signing anything", async () => {
    const fake = project();
    expect(await buildApp(fake, ["--app", "--dmg", "--appcast"])).toEqual({
      code: EXIT.failure,
      out: PACKED,
      err: ["notcho build --app: --appcast is the feed of app.updates, which notcho.json doesn't have: add its feedUrl and publicKey"],
    });
    expect(calls(fake)).toEqual([]);
  });

  it.each([
    [
      { code: 127, stderr: "" },
      "--appcast needs Sparkle's sign_update on your PATH: download Sparkle from https://github.com/sparkle-project/Sparkle/releases and add its bin folder to PATH",
    ],
    [
      { code: 1, stdout: "ERROR! Signing key not found for account ed25519. Please run generate_keys tool first\n" },
      "sign_update couldn't sign Focus.dmg: ERROR! Signing key not found for account ed25519. Please run generate_keys tool first",
    ],
    [{ code: 1, stderr: "Error: Missing expected argument\n" }, "sign_update couldn't sign Focus.dmg: Error: Missing expected argument"],
    [{ stdout: "nothing\n" }, "sign_update printed no signature for Focus.dmg: nothing"],
  ])("fails without a feed when sign_update does: %j", async (signUpdate, message) => {
    const fake = project({}, { app: UPDATING, signUpdate });
    expect((await buildApp(fake, ["--app", "--dmg", "--appcast"])).err).toEqual([`notcho build --app: ${message}`]);
    expect(fake.files.has(APPCAST)).toBe(false);
  });

  it("writes no feed when notarization fails", async () => {
    const fake = project(keyed(), { app: UPDATING, staple: { code: 1, stderr: "no\n" } });
    expect((await buildApp(fake, ["--app", "--dmg", "--notarize", "--appcast"], { "--sign": IDENTITY, ...NOTARY })).code).toBe(
      EXIT.failure,
    );
    expect(fake.runs.some((call) => call.command === "sign_update")).toBe(false);
  });

  it.each([
    [["--app", "--appcast"], {}, "--appcast is the update feed of the DMG: add --dmg"],
    [["--appcast"], {}, "--appcast is for --app: add --app"],
    [["--dmg"], {}, "--dmg is for --app: add --app"],
    [[], { "--sign": IDENTITY }, "--sign is for --app: add --app"],
    [["--app", "--notarize"], NOTARY, "--notarize needs a Developer ID signature: add --sign <identity>"],
    [
      ["--app", "--notarize"],
      { "--sign": IDENTITY, "--key": "k.p8" },
      "--notarize needs --key-id and --issuer, of your App Store Connect API key",
    ],
    [["--app"], { "--sign": IDENTITY, "--issuer": "x" }, "--issuer is for --notarize: add --notarize"],
  ] as const)("refuses %j %j", async (flags, values, message) => {
    const fake = project();
    expect(await buildApp(fake, [...flags], { ...values })).toEqual({ code: EXIT.usage, out: [], err: [`notcho build: ${message}`] });
  });

  it.each(["linux", "win32"] as const)("signs, notarizes and makes DMGs on macOS only, not %s", async (platform) => {
    const fake = project({}, { platform });
    expect(await buildApp(fake, ["--app", "--dmg"])).toEqual({
      code: EXIT.failure,
      out: [],
      err: ["notcho build --app: --sign, --notarize and --dmg use Apple's tools, so they run on macOS only"],
    });
  });
});

describe("notcho dev --standalone (spec §18)", () => {
  const HOME = join("/", "Users", "me");
  const UI = join("/", "opt", "notcho ui");
  const DEVELOPER = join(
    HOME,
    "Library",
    "Containers",
    "com.example.focus",
    "Data",
    "Library",
    "Application Support",
    "com.example.focus",
    "developer.json",
  );
  const TOKEN = "00112233445566778899aabbccddeeff";
  const env = { HOME, NOTCHO_SIMULATOR_UI: UI };
  const standalone = (options: Options = {}, connected = true) => {
    const fake = project({}, { ...options, env: { ...env, ...options.env } });
    fake.files.set(join(UI, "index.html"), "<!doctype html>");
    if (connected) fake.files.set(DEVELOPER, JSON.stringify({ port: 4321, token: TOKEN }));
    return fake;
  };
  const dev = (fake: ReturnType<typeof project>) =>
    devCommand(fake.ports).run({ project: root, projects: [root], flags: new Set(["--standalone", "--no-open"]), operands: [] });
  const sent = (socket: FakeSocket) => socket.messages().filter((m) => m.type === "dev.load");

  it("builds a development app, signs it ad hoc, opens it and loads the plugin into it on each save", async () => {
    const fake = standalone();
    const running = dev(fake);
    await vi.waitFor(() => expect(fake.processes).toHaveLength(1));
    expect(JSON.parse(text(fake, "Contents/Resources/notcho-app.json") as string)).toEqual({
      plugin: `Plugins/${PACKAGE}`,
      app: DEFAULTS,
      development: true,
    });
    expect(fake.runs.filter((call) => ["codesign", "open"].includes(call.command)).map((call) => [call.command, ...call.args])).toEqual([
      ["codesign", "--force", "--sign", "-", "--entitlements", join(TEMPLATE, "notcho.entitlements"), APP],
      ["open", APP],
    ]);
    expect(fake.out).toContain("notcho dev: opened dist/Focus.app, a development build");
    const socket = fake.sockets[0] as FakeSocket;
    expect(socket.url).toBe(`ws://127.0.0.1:4321/developer?token=${TOKEN}`);
    expect(sent(socket)).toHaveLength(1);
    expect(fake.out).toContain("notcho dev: allow com.example.focus in Focus (Settings → Developer) to load it there");
    socket.write(JSON.stringify({ v: 1, type: "plugin.loaded", payload: { plugin: "com.example.focus", version: "1.0.0" } }));
    expect(fake.out).toContain("notcho dev: com.example.focus 1.0.0 started in Focus");
    socket.write(JSON.stringify({ v: 1, id: "1", type: "dev.load", payload: null }));
    expect(fake.out).toContain(`notcho dev: loaded com.example.focus into Focus from ${root}`);

    fake.watchers.get(root)?.("src/index.ts");
    fake.tick();
    await vi.waitFor(() => expect(sent(socket)).toHaveLength(2));
    fake.interrupt();
    const host = fake.processes[0];
    await vi.waitFor(() => expect(host?.closed).toBe(true));
    host?.exit(0);
    expect(await running).toBe(EXIT.ok);
    expect(socket.closed).toBe(true);
  });

  it("waits for the app's developer connection, saying once how to turn it on, through stale files and refusals", async () => {
    let refuse = 1;
    const fake = standalone({ connect: () => refuse-- <= 0 }, false);
    const running = dev(fake);
    await vi.waitFor(() => expect(fake.timers.size).toBe(1));
    expect([...fake.timers][0]?.ms).toBe(RETRY_MS);
    expect(fake.out.at(-1)).toBe(
      "notcho dev: waiting for Focus's developer connection: turn on Developer Mode in its menu bar item's menu",
    );
    fake.tick();
    await vi.waitFor(() => expect(fake.timers.size).toBe(1));
    // The app writes its file, but an earlier run's listener is gone: turned away, so it tries again.
    fake.files.set(DEVELOPER, JSON.stringify({ port: 4321, token: TOKEN }));
    fake.tick();
    await vi.waitFor(() => expect(fake.timers.size).toBe(1));
    fake.tick();
    await vi.waitFor(() => expect(fake.processes).toHaveLength(1));
    expect(fake.out.filter((line) => line.includes("waiting for"))).toHaveLength(1);
    expect(fake.sockets).toHaveLength(1);
    fake.interrupt();
    await vi.waitFor(() => expect(fake.processes[0]?.closed).toBe(true));
    fake.processes[0]?.exit(0);
    expect(await running).toBe(EXIT.ok);
  });

  it("stops waiting on Ctrl-C, with nothing started", async () => {
    const fake = standalone({}, false);
    const running = dev(fake);
    await vi.waitFor(() => expect(fake.timers.size).toBe(1));
    fake.interrupt();
    expect(await running).toBe(EXIT.ok);
    expect(fake.timers.size).toBe(0);
    expect(fake.processes).toEqual([]);
  });

  it("signs a development app that has app.updates with notcho's own entitlements: it never updates", async () => {
    const fake = standalone({ app: UPDATING });
    const running = dev(fake);
    await vi.waitFor(() => expect(fake.processes).toHaveLength(1));
    expect(fake.runs.find((call) => call.command === "codesign")?.args).toContain(join(TEMPLATE, "notcho.entitlements"));
    expect(fake.temps.filter((dir) => dir.includes("entitlements"))).toEqual([]);
    fake.interrupt();
    await vi.waitFor(() => expect(fake.processes[0]?.closed).toBe(true));
    fake.processes[0]?.exit(0);
    expect(await running).toBe(EXIT.ok);
  });

  it("fails when the app can't be opened", async () => {
    const fake = standalone({ open: { code: 1, stderr: "LSOpenURLsWithRole() failed with error -10810\n" } });
    expect(await dev(fake)).toBe(EXIT.failure);
    expect(fake.err).toEqual(["notcho dev: couldn't open dist/Focus.app: LSOpenURLsWithRole() failed with error -10810"]);
    expect(fake.processes).toEqual([]);
  });

  it("fails when the ad hoc signature does", async () => {
    const fake = standalone({ codesign: { code: 1, stderr: "Focus.app: bundle format unrecognized\n" } });
    expect(await dev(fake)).toBe(EXIT.failure);
    expect(fake.err).toEqual(["notcho dev: codesign failed: Focus.app: bundle format unrecognized"]);
    expect(fake.runs.some((call) => call.command === "open")).toBe(false);
  });

  it("stops at a build that fails, and at an app it can't assemble, before opening anything", async () => {
    const broken = standalone({ buildFails: true });
    expect(await dev(broken)).toBe(EXIT.failure);
    const iconless = standalone({ app: { ...DEFAULTS, icon: "assets/icon.png" } });
    expect(await dev(iconless)).toBe(EXIT.failure);
    expect(iconless.err).toEqual(["notcho dev: the app's icon, assets/icon.png, isn't there"]);
    for (const fake of [broken, iconless]) expect(fake.runs.some((call) => call.command === "open")).toBe(false);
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

  it("sets Sparkle's keys once, a stale true or false the template had included, and drops them without updates", () => {
    const stale = PLIST.replace(
      "</dict>",
      "\t<key>SUEnableInstallerLauncherService</key>\n\t<false/>\n\t<key>SUFeedURL</key>\n\t<string>old</string>\n</dict>",
    );
    const updating = infoPlist(stale, UPDATING);
    expect(updating.match(/<key>SUEnableInstallerLauncherService<\/key>/g)).toHaveLength(1);
    expect(updating).not.toContain("<false/>");
    expect(updating).toContain(`<key>SUFeedURL</key>\n\t<string>${FEED}</string>`);
    expect(infoPlist(stale, DEFAULTS)).not.toMatch(/SUFeedURL|SUEnableInstallerLauncherService/);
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
