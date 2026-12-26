import { createHash } from "node:crypto";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import type { RunResult } from "../src/ports.ts";
import { appTemplate, cacheFolder, TEMPLATE_PACKAGE, templateLinks } from "../src/template.ts";
import { fakePorts, type Run } from "./fakes.ts";

const HOME = join("/", "Users", "me with space");
const CACHE = join(HOME, "Library", "Caches", "notcho", "app-macos", "1.2.3");
const CACHED = join(CACHE, "node_modules", "@notcho", "app-macos");
const EXECUTABLE = "notcho.app/Contents/MacOS/notcho";
const sha = (text: string) => createHash("sha256").update(text).digest("hex");

/** A template package's files under `dir`: its package.json at `version`, the app, and SHA256SUMS listing them. */
function template(dir: string, version = "1.2.3", sums?: string): Record<string, string> {
  const files = { [EXECUTABLE]: "binary", "notcho.entitlements": "<plist/>" };
  const listed =
    sums ??
    Object.entries(files)
      .map(([file, text]) => `${sha(text)}  ${file}\n`)
      .join("");
  return Object.fromEntries(
    [...Object.entries(files), ["package.json", JSON.stringify({ name: TEMPLATE_PACKAGE, version })], ["SHA256SUMS", listed]].map(
      ([file, text]) => [join(dir, ...(file as string).split("/")), text as string],
    ),
  );
}

function setup(init: { files?: Record<string, string>; env?: Record<string, string>; fetch?: (call: Run) => Partial<RunResult> } = {}) {
  let fetched: Record<string, string> = {};
  const fake = fakePorts({
    files: init.files ?? {},
    env: { HOME, ...init.env },
    run: (call) => {
      for (const [path, text] of Object.entries(fetched)) fake.files.set(path, text);
      return init.fetch?.(call);
    },
  });
  /** What the next `bun add` writes. */
  const serve = (files: Record<string, string>) => {
    fetched = files;
  };
  return { ...fake, serve };
}

describe("the prebuilt host template, @notcho/app-macos (spec §18, §22)", () => {
  it("is fetched with bun at the CLI's own version into the cache, the first time", async () => {
    const fake = setup();
    fake.serve(template(CACHED));
    expect(await appTemplate(fake.ports)).toEqual({ path: CACHED });
    expect(fake.runs).toEqual([{ command: "bun", args: ["add", "--exact", "@notcho/app-macos@1.2.3"], cwd: CACHE }]);
    expect(fake.files.get(join(CACHE, "package.json"))).toBe("{}\n");
  });

  it("comes from the cache when it is there, so it works offline", async () => {
    const fake = setup({ files: template(CACHED) });
    expect(await appTemplate(fake.ports)).toEqual({ path: CACHED });
    expect(fake.runs).toEqual([]);
  });

  it("is fetched again when the cached copy doesn't match its checksums (an interrupted fetch)", async () => {
    const fake = setup({ files: { ...template(CACHED), [join(CACHED, "notcho.app", "Contents", "MacOS", "notcho")]: "half" } });
    fake.serve(template(CACHED));
    expect(await appTemplate(fake.ports)).toEqual({ path: CACHED });
    expect(fake.removed).toContain(CACHE);
    expect(fake.runs).toHaveLength(1);
  });

  it("is fetched again when the cache holds another version", async () => {
    const fake = setup({ files: template(CACHED, "1.2.2") });
    fake.serve(template(CACHED));
    expect(await appTemplate(fake.ports)).toEqual({ path: CACHED });
    expect(fake.runs).toHaveLength(1);
  });

  it("is refused when the fetched copy doesn't match its checksums", async () => {
    const fake = setup();
    fake.serve({ ...template(CACHED), [join(CACHED, "notcho.entitlements")]: "changed" });
    expect(await appTemplate(fake.ports)).toEqual({
      error: "@notcho/app-macos@1.2.3: notcho.entitlements doesn't match its checksum in SHA256SUMS",
    });
  });

  it("is refused when a listed file is missing", async () => {
    const fake = setup();
    const files = template(CACHED);
    delete files[join(CACHED, "notcho.entitlements")];
    fake.serve(files);
    expect(await appTemplate(fake.ports)).toEqual({
      error: "@notcho/app-macos@1.2.3: notcho.entitlements doesn't match its checksum in SHA256SUMS",
    });
  });

  it("is refused when notcho.app holds a file SHA256SUMS doesn't list, which would be copied and signed unchecked", async () => {
    const fake = setup();
    fake.serve({ ...template(CACHED), [join(CACHED, "notcho.app", "Contents", "Resources", "extra.dylib")]: "evil" });
    expect(await appTemplate(fake.ports)).toEqual({
      error: "@notcho/app-macos@1.2.3: notcho.app/Contents/Resources/extra.dylib isn't listed in SHA256SUMS",
    });
  });

  it("is refused when notcho.app holds a symlink, which SHA256SUMS never lists", async () => {
    const chosen = join("/", "templates", "linked");
    const link = join(chosen, "notcho.app", "Contents", "Frameworks");
    const fake = fakePorts({ files: template(chosen), env: { HOME, NOTCHO_APP_TEMPLATE: chosen }, kinds: { [link]: "symlink" } });
    expect(await appTemplate(fake.ports)).toEqual({
      error: "NOTCHO_APP_TEMPLATE: notcho.app/Contents/Frameworks isn't listed in SHA256SUMS",
    });
  });

  it("is refused when its SYMLINKS isn't listed in SHA256SUMS, so its links would go unchecked", async () => {
    const fake = setup();
    fake.serve({ ...template(CACHED), [join(CACHED, "SYMLINKS")]: "notcho.app/a\tb\n" });
    expect(await appTemplate(fake.ports)).toEqual({ error: "@notcho/app-macos@1.2.3: SYMLINKS isn't listed in SHA256SUMS" });
  });

  it("lists the symlinks SYMLINKS names, none without the file", () => {
    const links =
      "notcho.app/Contents/Frameworks/S.framework/S\tVersions/Current/S\nnotcho.app/Contents/Frameworks/S.framework/Versions/Current\tB\n";
    expect(templateLinks(fakePorts({ files: { [join("/t", "SYMLINKS")]: links } }).ports, "/t")).toEqual([
      ["Contents/Frameworks/S.framework/S", "Versions/Current/S"],
      ["Contents/Frameworks/S.framework/Versions/Current", "B"],
    ]);
    expect(templateLinks(fakePorts().ports, "/t")).toEqual([]);
  });

  it.each([
    "notcho.app/a",
    "notcho.app/Contents/a\t",
    "notcho.app/../evil\tnotcho.app/x",
    "notcho.app//a\tb",
    "notcho.app/a\tb\tc",
    "notcho.app/a\t/etc/passwd",
    "other.app/a\tb",
    "other/notcho.app/a\tb",
    "notcho.app/\tb",
    "notcho.app/../a\tb",
    "notcho.app/./a\tb",
    "notcho.app/Contents/a\t../../b",
    "notcho.app/a/b\t../../../x",
  ])("refuses a SYMLINKS line that would leave notcho.app: %j", (line) => {
    const ports = fakePorts({ files: { [join("/t", "SYMLINKS")]: `${line}\n` } }).ports;
    expect(templateLinks(ports, "/t")).toEqual({
      error: `SYMLINKS has a line that isn't "<link in notcho.app>\\t<target in notcho.app>": ${line}`,
    });
  });

  it("refuses a symlink under another, which the first one's target would move", () => {
    const ports = fakePorts({ files: { [join("/t", "SYMLINKS")]: "notcho.app/a\tContents\nnotcho.app/a/b\tc\n" } }).ports;
    expect(templateLinks(ports, "/t")).toEqual({
      error: `SYMLINKS has a line that isn't "<link in notcho.app>\\t<target in notcho.app>": notcho.app/a/b\tc`,
    });
  });

  it.each([
    // z is a link to notcho.app/Contents, so its `..` is notcho.app and the next ones climb out of it.
    "notcho.app/Contents/Frameworks/z\t../../Contents\nnotcho.app/w\tContents/Frameworks/z/../../../Contents",
    "notcho.app/Contents/Frameworks/z\t../../Contents\nnotcho.app/Contents/w\t../Contents/Frameworks/z/../../../x",
    "notcho.app/Contents/a\tb/../c",
    "notcho.app/Contents/a\t../b/./../c",
    // A link to a folder it is in: a loop.
    "notcho.app/Contents/a/b\t../..",
  ])("refuses a target that climbs after a name, which may be another link, or only climbs: %j", (lines) => {
    const ports = fakePorts({ files: { [join("/t", "SYMLINKS")]: `${lines}\n` } }).ports;
    expect(templateLinks(ports, "/t")).toEqual({
      error: `SYMLINKS has a line that isn't "<link in notcho.app>\\t<target in notcho.app>": ${lines.split("\n").at(-1)}`,
    });
  });

  it("takes a target that climbs first, then goes through another link", () => {
    const links =
      "notcho.app/Contents/Frameworks/S.framework/Versions/Current\tB\nnotcho.app/Contents/MacOS/s\t../Frameworks/S.framework/Versions/Current/S\n";
    expect(templateLinks(fakePorts({ files: { [join("/t", "SYMLINKS")]: links } }).ports, "/t")).toEqual([
      ["Contents/Frameworks/S.framework/Versions/Current", "B"],
      ["Contents/MacOS/s", "../Frameworks/S.framework/Versions/Current/S"],
    ]);
  });

  it("is refused without SHA256SUMS", async () => {
    const fake = setup();
    const files = template(CACHED);
    delete files[join(CACHED, "SHA256SUMS")];
    fake.serve(files);
    expect(await appTemplate(fake.ports)).toEqual({ error: `@notcho/app-macos@1.2.3: ${CACHED} has no SHA256SUMS` });
  });

  it("is refused when SHA256SUMS has a line that isn't a checksum and a file", async () => {
    const fake = setup();
    fake.serve(template(CACHED, "1.2.3", `${sha("binary")}  ${EXECUTABLE}\nx${sha("binary")}  ${EXECUTABLE}\n`));
    expect(await appTemplate(fake.ports)).toEqual({
      error: `@notcho/app-macos@1.2.3: SHA256SUMS has a line that isn't "<sha256>  <file>": x${sha("binary")}  ${EXECUTABLE}`,
    });
  });

  it("is refused when SHA256SUMS doesn't list the app's executable", async () => {
    const fake = setup();
    fake.serve(template(CACHED, "1.2.3", `${sha("<plist/>")} *notcho.entitlements\n`));
    expect(await appTemplate(fake.ports)).toEqual({
      error: `@notcho/app-macos@1.2.3: SHA256SUMS doesn't list ${EXECUTABLE}`,
    });
  });

  it("says why when bun can't fetch it, and drops the partial copy", async () => {
    const fake = setup({ fetch: () => ({ code: 1, stderr: "error: GET https://registry.npmjs.org/@notcho%2fapp-macos - 404\n" }) });
    expect(await appTemplate(fake.ports)).toEqual({
      error:
        "couldn't fetch @notcho/app-macos@1.2.3 (error: GET https://registry.npmjs.org/@notcho%2fapp-macos - 404); it is fetched once " +
        "per notcho version, then kept in the cache, so connect once, or set NOTCHO_APP_TEMPLATE to a template folder",
    });
    expect(fake.removed.filter((path) => path === CACHE)).toHaveLength(2);
  });

  it("says to install Bun when it isn't there", async () => {
    const fake = setup({ fetch: () => ({ code: 127 }) });
    expect(await appTemplate(fake.ports)).toEqual({ error: "Bun is needed to fetch @notcho/app-macos: install it from https://bun.sh" });
  });

  it("is the folder NOTCHO_APP_TEMPLATE names, checked, without fetching (a checkout's)", async () => {
    const chosen = join("/", "repo with space", "packaging", "npm", "app-macos");
    const fake = setup({ files: template(chosen), env: { NOTCHO_APP_TEMPLATE: chosen } });
    expect(await appTemplate(fake.ports)).toEqual({ path: chosen });
    expect(fake.runs).toEqual([]);
  });

  it("refuses a NOTCHO_APP_TEMPLATE of another version than the CLI's", async () => {
    const chosen = join("/", "templates", "old");
    const fake = setup({ files: template(chosen, "1.0.0"), env: { NOTCHO_APP_TEMPLATE: chosen } });
    expect(await appTemplate(fake.ports)).toEqual({
      error: `NOTCHO_APP_TEMPLATE: ${chosen} is the template of notcho 1.0.0; this notcho is 1.2.3`,
    });
  });

  it("refuses a NOTCHO_APP_TEMPLATE that isn't a template", async () => {
    const chosen = join("/", "nowhere");
    const fake = setup({ env: { NOTCHO_APP_TEMPLATE: chosen } });
    expect(await appTemplate(fake.ports)).toEqual({
      error: `NOTCHO_APP_TEMPLATE: ${chosen} is the template of notcho (no version); this notcho is 1.2.3`,
    });
  });

  it("needs a home folder for its cache", async () => {
    const fake = fakePorts({ env: {} });
    expect(await appTemplate(fake.ports)).toEqual({
      error: "there is no cache folder for @notcho/app-macos: HOME (LOCALAPPDATA on Windows) isn't set",
    });
  });
});

describe("the cache folder", () => {
  it.each([
    ["darwin", { HOME: "/Users/me" }, join("/Users/me", "Library", "Caches", "notcho")],
    ["darwin", { HOME: "/Users/me", XDG_CACHE_HOME: "/cache" }, join("/Users/me", "Library", "Caches", "notcho")],
    ["linux", { HOME: "/home/me" }, join("/home/me", ".cache", "notcho")],
    ["linux", { HOME: "/home/me", XDG_CACHE_HOME: "/cache" }, join("/cache", "notcho")],
    ["win32", { LOCALAPPDATA: "C:\\Users\\me\\AppData\\Local", HOME: "/home" }, join("C:\\Users\\me\\AppData\\Local", "notcho", "Cache")],
    ["win32", { HOME: "/home" }, undefined],
    ["linux", {}, undefined],
    ["darwin", { HOME: "" }, undefined],
  ] as const)("on %s with %j is %s", (platform, env, folder) => {
    expect(cacheFolder(fakePorts({ platform, env }).ports)).toBe(folder);
  });
});

describe("the Windows and Linux host templates, @notcho/app-windows and @notcho/app-linux (spec §15.8, §18)", () => {
  /** A template of `os`: its folder `notcho` with the executable, at the CLI's version, and its checksums. */
  function hostTemplate(dir: string, executable: string, extra: Record<string, string> = {}): Record<string, string> {
    const files = { [executable]: "binary", ...extra };
    const sums = Object.entries(files)
      .map(([file, text]) => `${sha(text)}  ${file}\n`)
      .join("");
    return Object.fromEntries(
      [...Object.entries(files), ["package.json", JSON.stringify({ version: "1.2.3" })], ["SHA256SUMS", sums]].map(([file, text]) => [
        join(dir, ...(file as string).split("/")),
        text as string,
      ]),
    );
  }

  it.each([
    ["windows", "@notcho/app-windows", "notcho/notcho.exe"],
    ["linux", "@notcho/app-linux", "notcho/notcho"],
  ] as const)("fetches the %s template, %s, into its own cache folder", async (os, name, executable) => {
    const cache = join(HOME, "Library", "Caches", "notcho", `app-${os}`, "1.2.3");
    const cached = join(cache, "node_modules", ...name.split("/"));
    const fake = setup();
    fake.serve(hostTemplate(cached, executable));
    expect(await appTemplate(fake.ports, os)).toEqual({ path: cached });
    expect(fake.runs).toEqual([{ command: "bun", args: ["add", "--exact", `${name}@1.2.3`], cwd: cache }]);
  });

  it("refuses a template of another OS, and anything in its folder SHA256SUMS doesn't list", async () => {
    const chosen = join("/", "templates", "windows");
    const env = { NOTCHO_APP_TEMPLATE: chosen };
    const mac = setup({ files: template(chosen), env });
    expect(await appTemplate(mac.ports, "windows")).toEqual({ error: `NOTCHO_APP_TEMPLATE: SHA256SUMS doesn't list notcho/notcho.exe` });
    const extra = setup({ files: { ...hostTemplate(chosen, "notcho/notcho.exe"), [join(chosen, "notcho", "evil.dll")]: "x" }, env });
    expect(await appTemplate(extra.ports, "windows")).toEqual({ error: "NOTCHO_APP_TEMPLATE: notcho/evil.dll isn't listed in SHA256SUMS" });
    const good = setup({ files: hostTemplate(chosen, "notcho/notcho.exe"), env });
    expect(await appTemplate(good.ports, "windows")).toEqual({ path: chosen });
  });
});
