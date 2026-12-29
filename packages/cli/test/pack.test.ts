import { join } from "node:path";
import { strToU8, unzipSync, zipSync } from "fflate";
import { describe, expect, it } from "vitest";
import { TARGET_FLAGS } from "../src/build.ts";
import { EXIT } from "../src/cli.ts";
import { exclusionReason, packCommand } from "../src/pack.ts";
import type { EntryKind, RunResult } from "../src/ports.ts";
import { fakePorts, TEMP } from "./fakes.ts";

const root = join("/", "Users", "me", "my plugin");
const at = (path: string) => join(root, ...path.split("/"));
const manifest = {
  schemaVersion: 1,
  id: "com.example.focus",
  name: "Focus",
  version: "1.0.0-beta.1",
  category: "widget",
  presentation: "on-demand",
  engines: { notcho: "^1.0.0" },
};
const PACKAGE = "com.example.focus-1.0.0-beta.1.notchoplugin";
const BUNDLE = "export default {};";
const MAP = '{"version":3,"sources":[],"mappings":""}';
const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
const MB = 1024 * 1024;

/** Where the platform package with the native notcho is installed. */
const NATIVE = join("/", "nm", "cli-darwin-arm64");
const NOTCHO = join(NATIVE, "bin", "notcho");

/** A plugin project whose `bun build` writes the bundle and its source map, plus `files`; the native
 * notcho is installed (unless `native` is false) and its `verify-package` answers `verified`. */
function project(
  files: Record<string, string | Uint8Array> = {},
  kinds: Record<string, EntryKind> = {},
  buildFails = false,
  {
    native = true,
    verified = { code: 0, stderr: "" } as Partial<RunResult>,
    signed = { code: 3, stderr: "notcho: no signing key\n" } as Partial<RunResult>,
    platform = "darwin" as NodeJS.Platform,
    arch = "arm64" as NodeJS.Architecture,
  } = {},
) {
  const fake = fakePorts({
    cwd: root,
    platform,
    arch,
    packages: native ? { "@notcho/cli-darwin-arm64": NATIVE, "@notcho/cli-win32-x64": NATIVE } : {},
    files: {
      ...Object.fromEntries(
        Object.entries({
          "notcho.json": JSON.stringify(manifest),
          "src/index.ts": BUNDLE,
          "node_modules/@notcho/sdk/package.json": JSON.stringify({ version: "0.4.2" }),
          ...files,
        }).map(([name, data]) => [at(name), data]),
      ),
      ...(native && { [NOTCHO]: "", [`${NOTCHO}.exe`]: "" }),
    },
    kinds: Object.fromEntries(Object.entries(kinds).map(([name, kind]) => [at(name), kind])),
    run: (call) => {
      if (call.args[0] === "--version") return { stdout: "1.4.5\n" };
      if (call.args[0] === "--print")
        return { stdout: JSON.stringify({ flavors: { staging: { idSuffix: ".staging", versionSuffix: ".staging" } } }) };
      // The core reads the file it is given, which must be there.
      if (call.args[0] === "verify-package")
        return fake.files.has(call.args[1] as string) ? verified : { code: 1, stderr: "notcho: no file" };
      if (call.args[0] === "sign-package") return fake.files.has(call.args[1] as string) ? signed : { code: 1, stderr: "notcho: no file" };
      if (buildFails) return { code: 1, stderr: "boom" };
      fake.files.set(at("dist/index.js"), BUNDLE);
      fake.files.set(at("dist/index.js.map"), MAP);
      return undefined;
    },
  });
  return fake;
}

async function pack(fake: ReturnType<typeof project>, values?: Map<string, string>, flags: string[] = []) {
  const code = await packCommand(fake.ports).run({
    project: root,
    projects: [root],
    flags: new Set(flags),
    operands: [],
    ...(values && { values }),
  });
  return { code, out: fake.out, err: fake.err };
}

const written = (fake: ReturnType<typeof project>) => fake.files.get(at(PACKAGE)) as Uint8Array;
const contents = (fake: ReturnType<typeof project>) => unzipSync(written(fake));
const BUILT = ["notcho build: wrote dist/index.js, dist/index.js.map and dist/notcho.json", "notcho build: no problems found"];

// Deflating tens of megabytes takes several seconds on Windows CI with coverage on.
const LARGE_PACKAGE_TIMEOUT = 60_000;

describe("notcho pack (spec §12.1, §18)", () => {
  it("is described for --help", () => {
    const command = packCommand(project().ports);
    expect(command.name).toBe("pack");
    expect(command.summary).toBe("build, then put dist/, assets/ and locales/ into <id>-<version>.notchoplugin");
    expect(command.flags).toEqual({
      ...TARGET_FLAGS,
      "--sign": "fail unless the package is signed (it is signed whenever a key exists: notcho keys)",
    });
  });

  it("packs a flavor under its own id and version, built in the mode asked for", async () => {
    const fake = project({ "notcho.config.ts": "", ".env.qa": "NOTCHO_PUBLIC_A=qa" });
    const { code } = await pack(
      fake,
      new Map([
        ["--flavor", "staging"],
        ["--mode", "qa"],
      ]),
    );
    expect(code).toBe(EXIT.ok);
    const flavored = "com.example.focus.staging-1.0.0-beta.1.staging.notchoplugin";
    expect(fake.files.has(at(flavored))).toBe(true);
    expect(fake.runs.find((call) => call.args[0] === "build")?.args).toContain('__NOTCHO_MODE__="qa"');
  });

  it("builds, then zips the packaged manifest, the bundle, its source map and the assets", async () => {
    const fake = project({ "assets/logo.png": PNG, "assets/icons/a b.WEBP": PNG, "assets/photo.jpeg": PNG });
    expect(await pack(fake)).toEqual({
      code: EXIT.ok,
      out: [...BUILT, "notcho pack: no problems found", `notcho pack: wrote ${PACKAGE} (6 files)`],
      err: [],
    });
    const files = contents(fake);
    expect(Object.keys(files)).toEqual([
      "notcho.json",
      "index.js",
      "index.js.map",
      "assets/icons/a b.WEBP",
      "assets/logo.png",
      "assets/photo.jpeg",
    ]);
    expect(JSON.parse(new TextDecoder().decode(files["notcho.json"]))).toEqual({ ...manifest, build: { sdk: "0.4.2", abi: 1 } });
    expect(new TextDecoder().decode(files["index.js"])).toBe(BUNDLE);
    expect(new TextDecoder().decode(files["index.js.map"])).toBe(MAP);
    expect(files["assets/logo.png"]).toEqual(PNG);
  });

  it("has the core's own reader check what it wrote, through the native notcho", async () => {
    const fake = project();
    expect((await pack(fake)).code).toBe(EXIT.ok);
    // Checked under a temporary name, so a refusal can't cost the package that was there before.
    const checked = join(TEMP, "notcho-pack-1", PACKAGE);
    expect(fake.runs.at(-1)).toEqual({ command: NOTCHO, args: ["verify-package", checked], cwd: root });
    expect(fake.removed).toContain(join(TEMP, "notcho-pack-1"));
    expect(fake.files.has(checked)).toBe(false);
  });

  describe("signing (ADR 0031)", () => {
    const SIG = '{"v":1,"statement":{},"signature":"x"}';
    const SIGNED_BY = "signed by 3475 0f98 bd59 fcfc (ed25519:iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w)";
    const checked = join(TEMP, "notcho-pack-1", PACKAGE);

    it("signs with the developer's key when one exists, then has the core check the signed package", async () => {
      const fake = project({}, {}, false, { signed: { code: 0, stdout: SIG }, verified: { code: 0, stdout: `${SIGNED_BY}\n` } });
      // The core checks the package with its signature in it.
      const run = fake.ports.run;
      let checkedFiles: string[] = [];
      fake.ports.run = (command, args, cwd) => {
        if (args[0] === "verify-package") checkedFiles = Object.keys(unzipSync(fake.files.get(args[1] as string) as Uint8Array));
        return run(command, args, cwd);
      };
      expect(await pack(fake)).toEqual({
        code: EXIT.ok,
        out: [...BUILT, "notcho pack: no problems found", `notcho pack: wrote ${PACKAGE} (4 files)`, `notcho pack: ${SIGNED_BY}`],
        err: [],
      });
      expect(new TextDecoder().decode(contents(fake)["notcho.sig"])).toBe(SIG);
      expect(checkedFiles).toEqual(["notcho.json", "index.js", "index.js.map", "notcho.sig"]);
      expect(fake.runs.slice(-2)).toEqual([
        { command: NOTCHO, args: ["sign-package", checked], cwd: root },
        { command: NOTCHO, args: ["verify-package", checked], cwd: root },
      ]);
    });

    it("keeps the package the marketplace countersigned when its files are unchanged, as an app build must bundle it", async () => {
      const countersigned = (sig: Record<string, unknown>) =>
        zipSync({ "notcho.json": strToU8("{}"), "notcho.sig": strToU8(JSON.stringify(sig)) });
      const ours = { signature: "x", statement: {}, v: 1, countersignature: { key: "k", signature: "m" } };
      const signing = { signed: { code: 0, stdout: SIG }, verified: { code: 0, stdout: `${SIGNED_BY}\n` } };
      const kept = countersigned(ours);
      const fake = project({ [PACKAGE]: kept }, {}, false, signing);
      expect(await pack(fake)).toEqual({
        code: EXIT.ok,
        out: [
          ...BUILT,
          "notcho pack: no problems found",
          `notcho pack: kept the countersigned ${PACKAGE}: its files are unchanged`,
          `notcho pack: ${SIGNED_BY}`,
        ],
        err: [],
      });
      expect(written(fake)).toBe(kept);
      // Anything else is replaced: other files (another signature), no countersignature, no signature, or not a package.
      for (const before of [
        countersigned({ ...ours, signature: "y" }),
        countersigned({ v: 1, statement: {}, signature: "x" }),
        zipSync({ "notcho.sig": strToU8("null") }),
        zipSync({ "notcho.sig": strToU8("{") }),
        zipSync({ "notcho.json": strToU8("{}") }),
        "old",
      ]) {
        const other = project({ [PACKAGE]: before }, {}, false, signing);
        expect((await pack(other)).out.at(-2)).toBe(`notcho pack: replaced ${PACKAGE} (4 files)`);
        expect(new TextDecoder().decode(contents(other)["notcho.sig"])).toBe(SIG);
      }
      // Unsigned, there is no signature to compare: replaced.
      const unsigned = project({ [PACKAGE]: kept });
      expect((await pack(unsigned)).out.at(-1)).toBe(`notcho pack: replaced ${PACKAGE} (3 files)`);
    });

    it("packs unsigned, saying nothing of it, when there is no key", async () => {
      const fake = project();
      expect((await pack(fake)).out.at(-1)).toBe(`notcho pack: wrote ${PACKAGE} (3 files)`);
      expect(Object.keys(contents(fake))).not.toContain("notcho.sig");
    });

    it("packs unsigned but says so when the keychain couldn't be reached, as a key may be in it", async () => {
      const unreachable = "notcho: the keychain's notcho key couldn't be read: no Secret Service; a key in it can't sign\n";
      const fake = project({}, {}, false, { signed: { code: 4, stderr: unreachable } });
      const { code, out } = await pack(fake);
      expect(code).toBe(EXIT.ok);
      expect(out.slice(-3)).toEqual([
        `${PACKAGE}: warning: not signed: the keychain's notcho key couldn't be read: no Secret Service; a key in it can't sign`,
        "notcho pack: 0 errors, 1 warning",
        `notcho pack: wrote ${PACKAGE} (3 files)`,
      ]);
      expect(Object.keys(contents(fake))).not.toContain("notcho.sig");
      const signing = project({}, {}, false, { signed: { code: 4, stderr: unreachable } });
      expect((await pack(signing, undefined, ["--sign"])).code).toBe(EXIT.failure);
      expect(signing.files.has(at(PACKAGE))).toBe(false);
    });

    it("with --sign, fails without a key and writes nothing", async () => {
      const fake = project({ [PACKAGE]: "old" });
      expect(await pack(fake, undefined, ["--sign"])).toEqual({
        code: EXIT.failure,
        out: [...BUILT, `${PACKAGE}: error: not signed: no signing key`, "notcho pack: 1 error, 0 warnings"],
        err: [],
      });
      expect(fake.files.get(at(PACKAGE))).toBe("old");
      expect(fake.runs.some((run) => run.args[0] === "verify-package")).toBe(false);
    });

    it("with --sign, fails when there is no native notcho to sign with", async () => {
      const fake = project({}, {}, false, { native: false });
      const { code, out } = await pack(fake, undefined, ["--sign"]);
      expect(code).toBe(EXIT.failure);
      expect(out.at(-2)).toBe(
        `${PACKAGE}: error: not signed: @notcho/cli-darwin-arm64 isn't installed: reinstall @notcho/cli with its optional dependencies (not --omit=optional or --no-optional)`,
      );
      expect(fake.files.has(at(PACKAGE))).toBe(false);
    });

    it("fails with the reason when the key can't sign, whether or not --sign asked", async () => {
      for (const flags of [[], ["--sign"]]) {
        const fake = project({}, {}, false, { signed: { code: 1, stderr: "notcho: NOTCHO_SIGNING_KEY: the passphrase is wrong\n" } });
        const { code, out } = await pack(fake, undefined, flags);
        expect(code).toBe(EXIT.failure);
        expect(out.at(-2)).toBe(`${PACKAGE}: error: not signed: NOTCHO_SIGNING_KEY: the passphrase is wrong`);
        expect(fake.files.has(at(PACKAGE))).toBe(false);
      }
    });

    it("shows a reason without the notcho: prefix whole", async () => {
      const fake = project({}, {}, false, { signed: { code: 1, stderr: "keychain: notcho: locked\n" } });
      expect((await pack(fake)).out.at(-2)).toBe(`${PACKAGE}: error: not signed: keychain: notcho: locked`);
    });

    it("fails when the core refuses the signed package", async () => {
      const fake = project({}, {}, false, {
        signed: { code: 0, stdout: SIG },
        verified: { code: 1, stderr: "notcho: not a validly signed package: index.js changed after the package was signed\n" },
      });
      const { code, out } = await pack(fake);
      expect(code).toBe(EXIT.failure);
      expect(out.at(-2)).toBe(
        `${PACKAGE}: error: the core refuses the package: not a validly signed package: index.js changed after the package was signed`,
      );
    });
  });

  it("runs notcho.exe on Windows", async () => {
    const fake = project({}, {}, false, { platform: "win32", arch: "x64" });
    expect((await pack(fake)).code).toBe(EXIT.ok);
    expect(fake.runs.at(-1)?.command).toBe(`${NOTCHO}.exe`);
  });

  it("deletes the package and fails with the core's reason when the core refuses it", async () => {
    const fake = project({}, {}, false, { verified: { code: 1, stderr: "notcho: the package has no index.js\n" } });
    expect(await pack(fake)).toEqual({
      code: EXIT.failure,
      out: [...BUILT, `${PACKAGE}: error: the core refuses the package: the package has no index.js`, "notcho pack: 1 error, 0 warnings"],
      err: [],
    });
    expect(fake.files.has(at(PACKAGE))).toBe(false);
    expect(fake.temps.every((dir) => [...fake.files.keys()].every((file) => !file.startsWith(dir)))).toBe(true);
  });

  it("keeps the package that was there before when the core refuses the new one", async () => {
    const fake = project({ [PACKAGE]: "old" }, {}, false, { verified: { code: 1, stderr: "notcho: bad\n" } });
    expect((await pack(fake)).code).toBe(EXIT.failure);
    expect(fake.files.get(at(PACKAGE))).toBe("old");
  });

  it.each([
    ["release", ["release", "debug"], "darwin", "notcho"],
    ["debug", ["debug"], "darwin", "notcho"],
    ["release", ["release"], "win32", "notcho.exe"],
  ] as const)("in a checkout, checks with the notcho built in target/%s (%s)", async (profile, built, platform, exe) => {
    const checkout = join("/", "src", "notcho repo");
    const fake = project({}, {}, false, { native: false, platform, arch: platform === "win32" ? "x64" : "arm64" });
    fake.ports.resolvePackage = () => join(checkout, "packaging", "npm", "a-platform");
    for (const dir of built) fake.files.set(join(checkout, "target", dir, exe), "");
    expect(await pack(fake)).toMatchObject({
      code: EXIT.ok,
      out: [...BUILT, "notcho pack: no problems found", `notcho pack: wrote ${PACKAGE} (3 files)`],
    });
    expect(fake.runs.at(-1)?.command).toBe(join(checkout, "target", profile, exe));
  });

  it("in a checkout without a built notcho, packs with a warning saying how to build one", async () => {
    const checkout = join("/", "src", "notcho repo");
    const fake = project({}, {}, false, { native: false, platform: "win32", arch: "x64" });
    fake.ports.resolvePackage = () => join(checkout, "packaging", "npm", "win32-x64");
    const { code, out } = await pack(fake);
    expect(code).toBe(EXIT.ok);
    expect(out.slice(BUILT.length, BUILT.length + 1)).toEqual([
      `${PACKAGE}: warning: not checked with the core's own reader: ${join(checkout, "packaging", "npm", "win32-x64", "bin", "notcho.exe")} is missing; build one with cargo build -p notcho-cli in ${checkout}`,
    ]);
    expect(fake.runs.some((run) => run.args[0] === "verify-package")).toBe(false);
  });

  it("packs with a warning when the native notcho isn't installed to check the package", async () => {
    const fake = project({}, {}, false, { native: false });
    const { code, out } = await pack(fake);
    expect(code).toBe(EXIT.ok);
    expect(out.slice(BUILT.length)).toEqual([
      `${PACKAGE}: warning: not checked with the core's own reader: @notcho/cli-darwin-arm64 isn't installed: reinstall @notcho/cli with its optional dependencies (not --omit=optional or --no-optional)`,
      "notcho pack: 0 errors, 1 warning",
      `notcho pack: wrote ${PACKAGE} (3 files)`,
    ]);
    expect(fake.files.has(at(PACKAGE))).toBe(true);
    expect(fake.runs.some((run) => run.args[0] === "verify-package")).toBe(false);
  });

  it("gives byte-identical output for the same input, with a fixed time stamp whatever the time zone", async () => {
    const first = project({ "assets/logo.png": PNG });
    const second = project({ "assets/logo.png": PNG });
    await pack(first);
    await pack(second);
    expect(written(first)).toEqual(written(second));
    const header = new DataView(written(first).buffer, written(first).byteOffset);
    expect([header.getUint16(10, true), header.getUint16(12, true)]).toEqual([0, (1 << 5) | 1]);
  });

  it("packs without a source map or an assets folder", async () => {
    const fake = project();
    fake.ports.run = async (_, args) => {
      if (args[0] === "--version") return { code: 0, stdout: "1.4.5", stderr: "" };
      if (args[0] === "sign-package") return { code: 3, stdout: "", stderr: "" };
      fake.files.set(at("dist/index.js"), BUNDLE);
      return { code: 0, stdout: "", stderr: "" };
    };
    expect((await pack(fake)).code).toBe(EXIT.ok);
    expect(Object.keys(contents(fake))).toEqual(["notcho.json", "index.js"]);
  });

  it("stops when the build fails and writes nothing", async () => {
    const fake = project({}, {}, true);
    expect((await pack(fake)).code).toBe(EXIT.failure);
    expect(fake.err).toEqual(["boom", "notcho build: bun build failed"]);
    expect(fake.files.has(at(PACKAGE))).toBe(false);
  });

  it("replaces a package that is already there, and says so", async () => {
    const fake = project({ [PACKAGE]: "old" });
    expect((await pack(fake)).out.at(-1)).toBe(`notcho pack: replaced ${PACKAGE} (3 files)`);
    expect(Object.keys(contents(fake))).toHaveLength(3);
  });

  it("excludes and reports files outside the allowed set", async () => {
    const fake = project(
      {
        "assets/.DS_Store": "x",
        "assets/notes.txt": "x",
        "assets/logo.svg": "<svg/>",
        "assets/link.png": PNG,
        "assets/pipe": "",
        "assets/CON.png": PNG,
        "assets/aux/x.png": PNG,
        "assets/a:b.png": PNG,
        "assets/ok.gif": PNG,
        "dist/chunk-1.js": "x",
        "dist/old/index.js": "x",
        // What notcho build --app writes is no package's.
        "dist/Focus.app/Contents/Info.plist": "x",
        "dist/notes.app": "x",
      },
      { "assets/link.png": "symlink", "assets/pipe": "other" },
    );
    const { code, out } = await pack(fake);
    expect(code).toBe(EXIT.ok);
    expect(out.slice(BUILT.length)).toEqual([
      "dist/chunk-1.js: warning: not packed: a package holds only notcho.json, index.js and index.js.map from dist/",
      "dist/notes.app: warning: not packed: a package holds only notcho.json, index.js and index.js.map from dist/",
      "dist/old: warning: not packed: a package holds only notcho.json, index.js and index.js.map from dist/",
      "assets/.DS_Store: warning: not packed: assets/ holds PNG, JPEG, GIF and WebP images only",
      "assets/CON.png: warning: not packed: a reserved file name on Windows",
      "assets/a:b.png: warning: not packed: a package path can't hold `\\`, `:` or control characters",
      "assets/aux: warning: not packed: a reserved file name on Windows",
      "assets/link.png: warning: not packed: a symlink",
      "assets/logo.svg: warning: not packed: assets/ holds PNG, JPEG, GIF and WebP images only",
      "assets/notes.txt: warning: not packed: assets/ holds PNG, JPEG, GIF and WebP images only",
      "assets/pipe: warning: not packed: not a file or folder",
      "notcho pack: 0 errors, 11 warnings",
      `notcho pack: wrote ${PACKAGE} (4 files)`,
    ]);
    expect(Object.keys(contents(fake))).toEqual(["notcho.json", "index.js", "index.js.map", "assets/ok.gif"]);
  });

  it("leaves out assets/ whole when it is itself a symlink, which could reach anywhere", async () => {
    const fake = project({ "assets/logo.png": PNG }, { assets: "symlink" });
    const { code, out } = await pack(fake);
    expect(code).toBe(EXIT.ok);
    expect(out.slice(BUILT.length)).toEqual([
      "assets: warning: not packed: a symlink",
      "notcho pack: 0 errors, 1 warning",
      `notcho pack: wrote ${PACKAGE} (3 files)`,
    ]);
    expect(Object.keys(contents(fake))).toEqual(["notcho.json", "index.js", "index.js.map"]);
  });

  it("packs the message catalogs in locales/, and leaves out anything else there", async () => {
    const fake = project(
      {
        "locales/en.json": '{"hi":"Hi"}',
        "locales/pt-BR.json": '{"hi":"Oi"}',
        "locales/notes.md": "",
        "locales/old/en.json": "{}",
        "src/index.tsx": "",
      },
      { "locales/old": "directory" },
    );
    const { code, out } = await pack(fake);
    expect(code).toBe(EXIT.ok);
    const why = "locales/ holds message catalogs only, each named by its language, such as en.json or pt-BR.json";
    expect(out.slice(BUILT.length)).toEqual([
      `locales/notes.md: warning: not packed: ${why}`,
      `locales/old: warning: not packed: ${why}`,
      "notcho pack: 0 errors, 2 warnings",
      `notcho pack: wrote ${PACKAGE} (5 files)`,
    ]);
    expect(Object.keys(contents(fake))).toEqual(["notcho.json", "index.js", "index.js.map", "locales/en.json", "locales/pt-BR.json"]);
  });

  it("leaves out locales/ whole when it is a symlink, and counts catalogs toward the package's size", async () => {
    const linked = project({ "locales/en.json": "{}" }, { locales: "symlink" });
    expect((await pack(linked)).out.slice(BUILT.length, BUILT.length + 1)).toEqual(["locales: warning: not packed: a symlink"]);
    const huge = project({ "locales/en.json": `{"a":"${"x".repeat(51 * 1024 * 1024)}"}` });
    const { code, out } = await pack(huge);
    expect(code).toBe(EXIT.failure);
    expect(out).toContain(`${PACKAGE}: error: the package would unpack to over 50 MB`);
  }, 30_000); // Builds and checks a 51 MB catalog: seconds on a CI runner.

  it("packs assets/ when only something else in the project is a symlink", async () => {
    const fake = project({ "assets/logo.png": PNG }, { shared: "symlink" });
    expect((await pack(fake)).code).toBe(EXIT.ok);
    expect(Object.keys(contents(fake))).toEqual(["notcho.json", "index.js", "index.js.map", "assets/logo.png"]);
  });

  it.each([
    ["logo.png", undefined],
    ["logo.PNG", undefined],
    ["a.jpg", undefined],
    ["a.JPEG", undefined],
    ["a.gif", undefined],
    ["a.webp", undefined],
    ["console.png", undefined],
    ["com10.png", undefined],
    ["beacon.png", undefined],
    ["nul", "a reserved file name on Windows"],
    ["Nul.tar.gz", "a reserved file name on Windows"],
    ["prn.png", "a reserved file name on Windows"],
    ["com1.png", "a reserved file name on Windows"],
    ["COM9.png", "a reserved file name on Windows"],
    ["lpt3.png", "a reserved file name on Windows"],
    ["com0.png", undefined],
    ["lpt0.png", undefined],
    ["conin$.png", "a reserved file name on Windows"],
    ["CONOUT$.gif", "a reserved file name on Windows"],
    ["com\u00b9.png", "a reserved file name on Windows"],
    ["LPT\u00b3.png", "a reserved file name on Windows"],
    ["con .png", "a reserved file name on Windows"],
    ["con\u3000.png", "a reserved file name on Windows"],
    ["con\ufeff.png", undefined],
    [" con.png", undefined],
    ["logo.png.", "a reserved file name on Windows"],
    ["logo.png ", "a reserved file name on Windows"],
    ["a\\b.png", "a package path can't hold `\\`, `:` or control characters"],
    ["a:b.png", "a package path can't hold `\\`, `:` or control characters"],
    ["a\u0007.png", "a package path can't hold `\\`, `:` or control characters"],
    ["a\u007f.png", "a package path can't hold `\\`, `:` or control characters"],
    ["png", "assets/ holds PNG, JPEG, GIF and WebP images only"],
    ["a.png.zip", "assets/ holds PNG, JPEG, GIF and WebP images only"],
    ["a.bmp", "assets/ holds PNG, JPEG, GIF and WebP images only"],
  ])("judges the asset name %j", (name, reason) => {
    expect(exclusionReason(name, "file")).toBe(reason);
  });

  it("judges folder names by the path rules only", () => {
    expect(exclusionReason("icons", "directory")).toBeUndefined();
    expect(exclusionReason("lpt1", "directory")).toBe("a reserved file name on Windows");
    expect(exclusionReason("icons.", "directory")).toBe("a reserved file name on Windows");
    expect(exclusionReason("icons ", "directory")).toBe("a reserved file name on Windows");
    for (const name of ["", ".", ".."]) expect(exclusionReason(name, "directory")).toBe("a package path has no empty, `.` or `..` segment");
    expect(exclusionReason("a:b", "directory")).toBe("a package path can't hold `\\`, `:` or control characters");
  });

  it("refuses names that are the same after case folding or Unicode normalisation, and writes nothing", async () => {
    const fake = project({ "assets/A.png": PNG, "assets/a.png": PNG, "assets/e\u0301.png": PNG, "assets/\u00e9.png": PNG });
    expect((await pack(fake)).out.slice(BUILT.length)).toEqual([
      "assets/a.png: error: assets/A.png is the same name once case and Unicode normalisation are ignored: rename one",
      "assets/\u00e9.png: error: assets/e\u0301.png is the same name once case and Unicode normalisation are ignored: rename one",
      "notcho pack: 2 errors, 0 warnings",
    ]);
    expect(fake.files.has(at(PACKAGE))).toBe(false);
  });

  it("folds case as the core does: simple lower-casing, so ß and ss stay apart", async () => {
    expect((await pack(project({ "assets/ß.png": PNG, "assets/ss.png": PNG }))).code).toBe(EXIT.ok);
  });

  it.each([
    ["zip", [0x50, 0x4b, 0x03, 0x04], 0],
    ["empty zip", [0x50, 0x4b, 0x05, 0x06], 0],
    ["gzip", [0x1f, 0x8b], 0],
    ["7-Zip", [0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c], 0],
    ["RAR", [0x52, 0x61, 0x72, 0x21, 0x1a, 0x07], 0],
    ["xz", [0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00], 0],
    ["zstd", [0x28, 0xb5, 0x2f, 0xfd], 0],
    ["bzip2", [0x31, 0x41, 0x59, 0x26, 0x53, 0x59], 4],
    ["POSIX tar", [0x75, 0x73, 0x74, 0x61, 0x72, 0x00], 257],
    ["GNU tar", [0x75, 0x73, 0x74, 0x61, 0x72, 0x20, 0x20, 0x00], 257],
  ])("refuses a nested %s archive, whatever its name", async (_, signature, offset) => {
    const data = new Uint8Array(offset + signature.length + 4);
    data.set(signature, offset);
    const fake = project({ "assets/photo.png": data });
    expect((await pack(fake)).out.slice(BUILT.length)).toEqual([
      "assets/photo.png: error: an archive: a package can't hold one",
      "notcho pack: 1 error, 0 warnings",
    ]);
    expect(fake.files.has(at(PACKAGE))).toBe(false);
  });

  it("accepts data that only starts like an archive's signature or has it in the wrong place", async () => {
    const fake = project({ "assets/a.png": new Uint8Array([0x50, 0x4b, 0x03]), "assets/b.png": new Uint8Array([0, 0x1f, 0x8b]) });
    expect((await pack(fake)).code).toBe(EXIT.ok);
  });

  it("allows 500 files and refuses more", async () => {
    const assets = (n: number) => Object.fromEntries(Array.from({ length: n }, (_, i) => [`assets/${i}.png`, PNG]));
    expect((await pack(project(assets(497)))).code).toBe(EXIT.ok);
    const fake = project(assets(498));
    expect((await pack(fake)).out.slice(BUILT.length)).toEqual([
      `${PACKAGE}: error: the package would hold 501 files; at most 500 are allowed`,
      "notcho pack: 1 error, 0 warnings",
    ]);
    expect(fake.files.has(at(PACKAGE))).toBe(false);
  });

  it("refuses a package that would unpack to over 50 MB", async () => {
    const fake = project({ "assets/big.png": new Uint8Array(50 * MB - BUNDLE.length - MAP.length) });
    expect((await pack(fake)).out.slice(BUILT.length, -1)).toEqual([`${PACKAGE}: error: the package would unpack to over 50 MB`]);
    expect(fake.files.has(at(PACKAGE))).toBe(false);
  });

  it(
    "allows exactly 50 MB unpacked and exactly 20 MB packed",
    async () => {
      const packaged = `${JSON.stringify({ ...manifest, build: { sdk: "0.4.2", abi: 1 } }, null, 2)}\n`;
      const unpacked = project({ "assets/big.png": new Uint8Array(50 * MB - BUNDLE.length - MAP.length - packaged.length) });
      expect((await pack(unpacked)).out.slice(BUILT.length, -1)).toEqual([`${PACKAGE}: error: the package would be over 20 MB`]);

      const probe = project({ "assets/zeros.png": new Uint8Array(MB) });
      await pack(probe);
      const overhead = written(probe).length - MB;
      const packed = project({ "assets/zeros.png": new Uint8Array(20 * MB - overhead) });
      expect((await pack(packed)).code).toBe(EXIT.ok);
      expect(written(packed).length).toBe(20 * MB);
    },
    LARGE_PACKAGE_TIMEOUT,
  );

  it(
    "stores what deflates more than 100:1 instead of refusing it, and refuses a package over 20 MB",
    async () => {
      const fits = project({ "assets/zeros.png": new Uint8Array(MB) });
      expect((await pack(fits)).code).toBe(EXIT.ok);
      expect(written(fits).length).toBeGreaterThan(MB);
      expect(contents(fits)["assets/zeros.png"]).toEqual(new Uint8Array(MB));

      const over = project({ "assets/zeros.png": new Uint8Array(20 * MB) });
      expect((await pack(over)).out.slice(BUILT.length)).toEqual([
        `${PACKAGE}: error: the package would be over 20 MB`,
        "notcho pack: 1 error, 0 warnings",
      ]);
      expect(over.files.has(at(PACKAGE))).toBe(false);
    },
    LARGE_PACKAGE_TIMEOUT,
  );

  it("deflates what compresses up to 100:1", async () => {
    let seed = 1;
    const digits = Array.from({ length: 64 * 1024 }, () => {
      seed = (seed * 1103515245 + 12345) % 2 ** 31;
      return "0123456789abcdef"[seed % 16];
    });
    const text = new TextEncoder().encode(digits.join(""));
    const fake = project({ "assets/noise.png": text });
    expect((await pack(fake)).code).toBe(EXIT.ok);
    expect(written(fake).length).toBeLessThan(text.length * 0.7);
  });
});
