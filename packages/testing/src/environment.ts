// Build environments and flavors (spec §18): the .env files of a mode, the NOTCHO_PUBLIC_ variables a bundle inlines, and
// the flavors of notcho.config.ts. Shared by `notcho build` and `render`, so a plugin builds the same in both.
import { join } from "node:path";
import { pathToFileURL } from "node:url";

/** Only variables with this prefix reach a bundle; everything a bundle holds is public. */
export const PUBLIC_PREFIX = "NOTCHO_PUBLIC_";
/** The project's config file, which holds its flavors. */
export const CONFIG = "notcho.config.ts";

/** What reading the environment needs from the outside world; the CLI's and `@notcho/test`'s ports both have it. */
export interface EnvPorts {
  env: Readonly<Record<string, string | undefined>>;
  exists(path: string): boolean;
  readText(path: string): string | undefined;
  run(command: string, args: readonly string[], cwd: string): Promise<{ code: number; stdout: string; stderr: string }>;
}

/** One variant of the plugin, built side by side with the others (dev, staging, prod); every field is optional. */
export interface Flavor {
  /** Added to the manifest's id (and the app section's own `bundleId`), so the flavor installs beside the others with its own storage and grants. */
  idSuffix?: string;
  /** Replaces the manifest's name. */
  name?: string;
  /** Added to the manifest's version, e.g. `-staging`. */
  versionSuffix?: string;
  /** Replaces the standalone app's icon, the manifest's `app.icon` (§12.2). */
  icon?: string;
  /** Replaces the manifest's `network` (its `hosts`). */
  network?: Record<string, unknown>;
  /** The mode it builds in, whose .env files it reads; else the command's. */
  mode?: string;
  /** Merged over the manifest's `app` section (§12.2), field by field; its `icon` wins over the flavor's. */
  app?: Record<string, unknown>;
}

/** `notcho.config.ts`'s default export. */
export interface NotchoConfig {
  flavors?: Record<string, Flavor>;
}

/** The mode and flavor a command line asks for. */
export interface Target {
  mode?: string | undefined;
  flavor?: string | undefined;
}

/** How to build: the mode, the flavor's overrides, and the `bun build` flags that inline the mode and variables (and, in production, fold them). */
export interface Environment {
  mode: string;
  flavor: Flavor | undefined;
  flags: string[];
}

/** A line of an env file that can't be read. */
export class EnvSyntaxError extends Error {
  readonly file: string;
  readonly line: number;
  readonly reason: string;
  constructor(file: string, line: number, reason: string) {
    super(`${file}:${line}: ${reason}`);
    this.file = file;
    this.line = line;
    this.reason = reason;
  }
}

const ASSIGNMENT = /^(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=[ \t]*(.*)$/;
const ESCAPES: Record<string, string> = { n: "\n", r: "\r", t: "\t" };

/**
 * An env file's variables: `NAME=value` lines (`export` allowed), blank lines and `#` comments skipped. A value is
 * unquoted (trimmed, ending at a ` #` comment), single-quoted (literal) or double-quoted (`\n`, `\r`, `\t`, `\"` and `\\`
 * unescaped); quoted ones may span lines. A later line wins.
 */
export function parseEnv(text: string, file: string): Record<string, string> {
  const values: Record<string, string> = {};
  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const line = i + 1;
    const content = (lines[i] as string).trim();
    if (content === "" || content.startsWith("#")) continue;
    const match = ASSIGNMENT.exec(content);
    if (match === null) throw new EnvSyntaxError(file, line, "expected NAME=value");
    const [, name, rest] = match as unknown as [string, string, string];
    const quote = rest.charAt(0);
    if (quote !== '"' && quote !== "'") {
      values[name] = rest.replace(/(?:^|\s+)#.*$/, "");
      continue;
    }
    let body = rest.slice(1);
    let end = closing(body, quote);
    while (end < 0 && i + 1 < lines.length) {
      body += `\n${lines[++i]}`;
      end = closing(body, quote);
    }
    if (end < 0) throw new EnvSyntaxError(file, line, `the value's ${quote} quote isn't closed`);
    const after = body.slice(end + 1).trim();
    if (after !== "" && !after.startsWith("#")) throw new EnvSyntaxError(file, line, "unexpected text after the value's closing quote");
    const raw = body.slice(0, end);
    values[name] = quote === "'" ? raw : raw.replace(/\\([nrt"\\])/g, (_, c: string) => ESCAPES[c] ?? c);
  }
  return values;
}

/** Where `quote` closes `body`, skipping a double quote's escapes; -1 when it doesn't. */
function closing(body: string, quote: string): number {
  for (let at = 0; at < body.length; at++) {
    if (quote === '"' && body[at] === "\\") at++;
    else if (body[at] === quote) return at;
  }
  return -1;
}

/** The env files a mode reads, each overriding the one before (Vite's and Expo's order). */
export const envFiles = (mode: string) => [".env", ".env.local", `.env.${mode}`, `.env.${mode}.local`];

/** The NOTCHO_PUBLIC_ variables of `mode`: its env files in order, then the shell's environment, which wins over them all. */
export function loadEnv(project: string, mode: string, ports: EnvPorts): Record<string, string> {
  const merged: Record<string, string | undefined> = {};
  for (const file of envFiles(mode)) {
    const text = ports.readText(join(project, file));
    if (text !== undefined) Object.assign(merged, parseEnv(text, file));
  }
  Object.assign(merged, ports.env);
  return Object.fromEntries(
    Object.entries(merged).filter((entry): entry is [string, string] => entry[0].startsWith(PUBLIC_PREFIX) && entry[1] !== undefined),
  );
}

/**
 * `bun build` flags that inline the mode (the SDK's `mode` and `isDevelopment`), `NODE_ENV` and each variable, and make
 * any other `process.env` read undefined, so nothing else reaches the bundle and it never names `process`.
 */
export function publicDefines(mode: string, vars: Record<string, string>): string[] {
  const define = (name: string, value: string) => ["--define", `${name}=${value}`];
  return [
    ...define("__NOTCHO_MODE__", JSON.stringify(mode)),
    ...define("process.env.NODE_ENV", JSON.stringify(mode === "production" ? "production" : "development")),
    ...Object.keys(vars)
      .sort()
      .flatMap((name) => define(`process.env.${name}`, JSON.stringify(vars[name]))),
    ...define("process.env", "{}"),
  ];
}

const NAME = /^[a-z][a-z0-9-]*$/;
const NAME_RULE = "use lowercase letters, digits and dashes, starting with a letter";

/** Why `mode` can't name a mode (it is part of the env files' names), or undefined. */
export function modeProblem(mode: string): string | undefined {
  if (!NAME.test(mode)) return `"${mode}" can't name a mode: ${NAME_RULE}`;
  if (mode === "local") return `"local" can't name a mode: .env.local is read in every mode`;
  return undefined;
}

const FLAVOR_FIELDS = {
  idSuffix: "string",
  name: "string",
  versionSuffix: "string",
  icon: "string",
  network: "object",
  mode: "string",
  app: "object",
};
const isObject = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);
const list = (items: readonly string[]) => (items.length === 1 ? items[0] : `${items.slice(0, -1).join(", ")} and ${items.at(-1)}`);

/** `value` as a config, or an error naming what is wrong with it. */
export function checkConfig(value: unknown): NotchoConfig {
  const fail = (message: string): never => {
    throw new Error(`${CONFIG}: ${message}`);
  };
  if (!isObject(value)) throw new Error(`${CONFIG} must export default an object, e.g. export default { flavors: { staging: {} } }`);
  for (const key of Object.keys(value)) if (key !== "flavors") fail(`unknown field "${key}"; the fields are flavors`);
  if (value.flavors === undefined) return value;
  if (!isObject(value.flavors)) return fail("flavors must be an object of flavors by name");
  for (const [name, flavor] of Object.entries(value.flavors)) {
    if (!NAME.test(name)) fail(`the flavor "${name}" needs another name: ${NAME_RULE}`);
    if (!isObject(flavor)) fail(`flavors.${name} must be an object`);
    for (const [field, given] of Object.entries(flavor as Record<string, unknown>)) {
      const kind = FLAVOR_FIELDS[field as keyof typeof FLAVOR_FIELDS];
      if (kind === undefined) fail(`flavors.${name}: unknown field "${field}"; the fields are ${list(Object.keys(FLAVOR_FIELDS))}`);
      if (kind === "string" ? typeof given !== "string" : !isObject(given))
        fail(`flavors.${name}.${field} must be ${kind === "string" ? "a string" : "an object"}`);
    }
    const mode = (flavor as Flavor).mode;
    const problem = mode === undefined ? undefined : modeProblem(mode);
    if (problem !== undefined) fail(`flavors.${name}.mode: ${problem}`);
  }
  return value;
}

/** The manifest as `flavor` builds it: its id, version and app bundle id suffixed, its name and network replaced, its app section merged. */
export function flavored(manifest: Record<string, unknown>, flavor: Flavor | undefined): Record<string, unknown> {
  if (flavor === undefined) return manifest;
  const { id, version } = manifest;
  const app = flavoredApp(manifest.app ?? undefined, flavor);
  return {
    ...manifest,
    ...(typeof id === "string" && flavor.idSuffix !== undefined && { id: id + flavor.idSuffix }),
    ...(flavor.name !== undefined && { name: flavor.name }),
    ...(typeof version === "string" && flavor.versionSuffix !== undefined && { version: version + flavor.versionSuffix }),
    ...(flavor.network !== undefined && { network: flavor.network }),
    ...(app !== undefined && { app }),
  };
}

/** The app section as `flavor` builds it, or undefined when it adds none; one that isn't an object is the manifest check's to report. */
function flavoredApp(app: unknown, flavor: Flavor): unknown {
  if (app === undefined && flavor.icon === undefined && flavor.app === undefined) return undefined;
  if (app !== undefined && !isObject(app)) return app;
  const section = app as Record<string, unknown> | undefined;
  const bundleId = section?.bundleId;
  return {
    ...section,
    ...(typeof bundleId === "string" && flavor.idSuffix !== undefined && { bundleId: bundleId + flavor.idSuffix }),
    ...(flavor.icon !== undefined && { icon: flavor.icon }),
    ...flavor.app,
  };
}

/** Reads the project's config with Bun, which runs TypeScript; its default export must be plain data. */
async function loadConfig(project: string, ports: EnvPorts): Promise<NotchoConfig> {
  const url = pathToFileURL(join(project, CONFIG)).href;
  const result = await ports.run("bun", ["--print", `JSON.stringify((await import(${JSON.stringify(url)})).default)`], project);
  if (result.code !== 0) throw new Error(`${CONFIG} didn't load: ${result.stderr.trim()}`);
  let value: unknown;
  try {
    value = JSON.parse(result.stdout);
  } catch {
    throw new Error(`${CONFIG} didn't load: it must export default plain data (JSON)`);
  }
  return checkConfig(value);
}

/**
 * How `project` builds for `target`: its flavor (read from notcho.config.ts only when one is asked for), then the mode
 * (`--mode`, else the flavor's, else `fallback`), then that mode's variables; or an error to report.
 */
export async function environment(
  project: string,
  target: Target,
  fallback: string,
  ports: EnvPorts,
): Promise<Environment | { error: string }> {
  try {
    let flavor: Flavor | undefined;
    if (target.flavor !== undefined) {
      const name = target.flavor;
      if (!ports.exists(join(project, CONFIG))) return { error: `--flavor ${name} needs ${CONFIG} in ${project}, with a ${name} flavor` };
      const flavors = (await loadConfig(project, ports)).flavors ?? {};
      flavor = Object.hasOwn(flavors, name) ? flavors[name] : undefined;
      if (flavor === undefined) {
        const names = Object.keys(flavors);
        const known = names.length === 0 ? "it has no flavors" : `its flavors are ${list(names)}`;
        return { error: `--flavor ${name}: ${CONFIG} has no flavor "${name}"; ${known}` };
      }
    }
    const problem = target.mode === undefined ? undefined : modeProblem(target.mode);
    if (problem !== undefined) return { error: `--mode: ${problem}` };
    const mode = target.mode ?? flavor?.mode ?? fallback;
    // A production bundle folds the inlined constants, which drops `if (isDevelopment)` code.
    const minify = mode === "production" ? ["--minify-syntax"] : [];
    return { mode, flavor, flags: [...publicDefines(mode, loadEnv(project, mode, ports)), ...minify] };
  } catch (error) {
    return { error: (error as Error).message };
  }
}
