import { createHash } from "node:crypto";
import { join, posix } from "node:path";
import type { Ports } from "./ports.ts";
import { parseObject } from "./project.ts";

/** The npm package holding the universal macOS host that `notcho build --app` copies (spec §18, §22). */
export const TEMPLATE_PACKAGE = "@notcho/app-macos";
/** The OSes `notcho build --app` makes an app for (spec §15.8). */
export type AppOs = "macos" | "windows" | "linux";
/** Each OS's template: its npm package, the app it holds (copied whole), and that app's executable, which every template lists. */
export const TEMPLATES: Record<AppOs, { name: string; app: string; executable: string }> = {
  macos: { name: TEMPLATE_PACKAGE, app: "notcho.app", executable: "notcho.app/Contents/MacOS/notcho" },
  windows: { name: "@notcho/app-windows", app: "notcho", executable: "notcho/notcho.exe" },
  linux: { name: "@notcho/app-linux", app: "notcho", executable: "notcho/notcho" },
};
/** The template's checksums, as `shasum -a 256` writes them, of every file it ships. */
export const SUMS = "SHA256SUMS";
/** The symlinks notcho.app holds (Sparkle.framework's), which npm can't pack: a `<link>\t<target>` line each, made again in the copy. */
export const LINKS = "SYMLINKS";
const NOT_FOUND = 127;
/** A line of SHA256SUMS: the hash, a space, then a space (text mode) or `*` (binary mode), then the file. */
const CHECKSUM = /^[0-9a-f]{64} [ *]./;

/** notcho's cache folder on this OS, or undefined when the variable it is under isn't set. */
export function cacheFolder(ports: Ports): string | undefined {
  const { HOME, XDG_CACHE_HOME, LOCALAPPDATA } = ports.env;
  if (ports.platform === "win32") return LOCALAPPDATA ? join(LOCALAPPDATA, "notcho", "Cache") : undefined;
  if (ports.platform !== "darwin" && XDG_CACHE_HOME) return join(XDG_CACHE_HOME, "notcho");
  if (!HOME) return undefined;
  return ports.platform === "darwin" ? join(HOME, "Library", "Caches", "notcho") : join(HOME, ".cache", "notcho");
}

/**
 * The folder of `os`'s template at the CLI's own version: NOTCHO_APP_TEMPLATE's, else the cached copy, else fetched with
 * `bun add` into the cache (once per version, so later builds work offline); every file checked against its checksum.
 */
export async function appTemplate(ports: Ports, os: AppOs = "macos"): Promise<{ path: string } | { error: string }> {
  const { name } = TEMPLATES[os];
  const chosen = ports.env.NOTCHO_APP_TEMPLATE;
  if (chosen) {
    const problem = templateProblem(ports, chosen, os);
    return problem ? { error: `NOTCHO_APP_TEMPLATE: ${problem}` } : { path: chosen };
  }
  const cache = cacheFolder(ports);
  if (cache === undefined) return { error: `there is no cache folder for ${name}: HOME (LOCALAPPDATA on Windows) isn't set` };
  const folder = join(cache, `app-${os}`, ports.version);
  const path = join(folder, "node_modules", ...name.split("/"));
  if (templateProblem(ports, path, os) === undefined) return { path };

  // A copy that is missing, of another version or damaged (an interrupted fetch) is fetched again.
  ports.remove(folder);
  ports.writeText(join(folder, "package.json"), "{}\n");
  const spec = `${name}@${ports.version}`;
  const fetched = await ports.run("bun", ["add", "--exact", spec], folder);
  if (fetched.code === NOT_FOUND) return { error: `Bun is needed to fetch ${name}: install it from https://bun.sh` };
  if (fetched.code !== 0) {
    ports.remove(folder);
    const why = fetched.stderr.trim().split("\n").at(-1);
    return {
      error:
        `couldn't fetch ${spec} (${why}); it is fetched once per notcho version, then kept in the cache, ` +
        "so connect once, or set NOTCHO_APP_TEMPLATE to a template folder",
    };
  }
  const problem = templateProblem(ports, path, os);
  return problem ? { error: `${spec}: ${problem}` } : { path };
}

/** What is wrong with `os`'s template in `path`, or undefined when it is the CLI's version and every file matches its checksum. */
function templateProblem(ports: Ports, path: string, os: AppOs): string | undefined {
  const { app, executable } = TEMPLATES[os];
  const version = parseObject(ports.readText(join(path, "package.json")))?.version;
  if (version !== ports.version) return `${path} is the template of notcho ${version ?? "(no version)"}; this notcho is ${ports.version}`;
  const sums = ports.readText(join(path, SUMS));
  if (sums === undefined) return `${path} has no ${SUMS}`;
  const lines = sums.split("\n").filter((line) => line !== "");
  const bad = lines.find((line) => !CHECKSUM.test(line));
  if (bad !== undefined) return `${SUMS} has a line that isn't "<sha256>  <file>": ${bad}`;
  const entries = lines.map((line) => [line.slice(0, 64), line.slice(66)] as const);
  if (!entries.some(([, file]) => file === executable)) return `${SUMS} doesn't list ${executable}`;
  // The whole app is copied and signed, so whatever it holds must be checked.
  const listed = new Set(entries.map(([, file]) => file));
  const unlisted = [...contents(ports, path, app), ...(ports.exists(join(path, LINKS)) ? [LINKS] : [])].find((file) => !listed.has(file));
  if (unlisted !== undefined) return `${unlisted} isn't listed in ${SUMS}`;
  for (const [hash, file] of entries) {
    const data = ports.readBytes(join(path, ...file.split("/")));
    if (data === undefined || createHash("sha256").update(data).digest("hex") !== hash) {
      return `${file} doesn't match its checksum in ${SUMS}`;
    }
  }
  return undefined;
}

/**
 * The symlinks to make in a copy of the template's notcho.app, as `[link, target]` with the link `/`-separated under
 * notcho.app, or why one can't be made: each stays inside the app, none is under another (whose target would move
 * it), and a target climbs (`..`) only before its first name, which may be another link: from there it only descends,
 * so a chain of links stays where each link's own check put it (and one that only climbs, to a folder it is in, is a loop). A template without the file has none.
 */
export function templateLinks(ports: Ports, path: string): [string, string][] | { error: string } {
  const lines = (ports.readText(join(path, LINKS)) ?? "").split("\n").filter((line) => line !== "");
  const links: [string, string][] = [];
  for (const line of lines) {
    const [link = "", target = "", ...rest] = line.split("\t");
    const resolved = posix.normalize(posix.join(posix.dirname(link), target));
    const inside = (file: string) => /^notcho\.app\/[^/]/.test(file) && posix.normalize(file) === file;
    const nested = lines.some((other) => link.startsWith(`${other.split("\t")[0]}/`));
    const parts = target.split("/");
    const climbsAfterName = parts.slice(parts.findIndex((part) => part !== "..")).includes("..");
    if (rest.length > 0 || target === "" || posix.isAbsolute(target) || !inside(link) || !inside(resolved) || nested || climbsAfterName)
      return { error: `${LINKS} has a line that isn't "<link in notcho.app>\\t<target in notcho.app>": ${line}` };
    links.push([link.slice("notcho.app/".length), target]);
  }
  return links;
}

/** The `/`-separated paths of everything under `dir` in `root` but its folders (symlinks too). */
const contents = (ports: Ports, root: string, dir: string): string[] =>
  ports
    .list(join(root, ...dir.split("/")))
    .flatMap(({ name, kind }) => (kind === "directory" ? contents(ports, root, `${dir}/${name}`) : [`${dir}/${name}`]));
