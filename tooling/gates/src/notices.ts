import { dirname } from "node:path";
import { isObject, parseJson } from "./json.ts";
import type { Linter } from "./lint.ts";
import type { Ports } from "./ports.ts";
import type { Context } from "./suites.ts";

export const NOTICES_FILE = "THIRD_PARTY_NOTICES";

/** The platforms the `notcho` binary and the app ship for (spec §18): a dependency only other platforms use isn't shipped. */
export const SHIPPED_TARGETS = [
  "aarch64-apple-darwin",
  "x86_64-apple-darwin",
  "x86_64-pc-windows-msvc",
  "x86_64-unknown-linux-gnu",
  "aarch64-unknown-linux-gnu",
];

/** A third-party package that ships with notcho. */
export interface Package {
  name: string;
  version: string;
  /** SPDX expression, or undefined when the package declares none. */
  licence: string | undefined;
  /** Folder holding the package's files (and its licence texts). */
  dir: string;
  source: "crates.io" | "npm" | "swiftpm";
}

class NoticesError extends Error {}

// ---- Licence expressions ---------------------------------------------------

/** GPL, LGPL and AGPL in any version or spelling. */
const COPYLEFT = /^[AL]?GPL/i;

/**
 * Whether an SPDX expression lets notcho use the package without copyleft terms: "ok" when some choice
 * of alternatives avoids every copyleft licence. Legacy "MIT/Apache-2.0" and lowercase "or" read as OR.
 */
export function classifyLicence(expression: string): "ok" | "copyleft" | "invalid" {
  const tokens = expression.replaceAll("/", " OR ").match(/[()]|[^\s()]+/g) ?? [];
  let at = 0;
  const keyword = (word: string) => {
    if (tokens[at]?.toUpperCase() !== word) return false;
    at++;
    return true;
  };
  const id = () => {
    const token = tokens[at];
    if (token === undefined || token === "(" || token === ")" || ["AND", "OR", "WITH"].includes(token.toUpperCase()))
      throw new NoticesError();
    at++;
    return token;
  };
  const atom = (): boolean => {
    if (tokens[at] !== "(") return !COPYLEFT.test(id());
    at++;
    const value = or();
    if (tokens[at++] !== ")") throw new NoticesError();
    return value;
  };
  const withException = () => {
    const value = atom();
    if (keyword("WITH")) id(); // An exception narrows a licence but doesn't remove its copyleft.
    return value;
  };
  const and = () => {
    let value = withException();
    while (keyword("AND")) value = withException() && value;
    return value;
  };
  const or = () => {
    let value = and();
    while (keyword("OR")) value = and() || value;
    return value;
  };
  try {
    const permissive = or();
    if (at !== tokens.length) return "invalid";
    return permissive ? "ok" : "copyleft";
  } catch {
    return "invalid";
  }
}

// ---- Cargo -------------------------------------------------------------------

/**
 * Registry packages reached from the workspace through normal (shipped) dependencies, from `cargo metadata` output.
 * Proc macros, and what only they use, run at build time and aren't shipped.
 */
export function cargoPackages(metadataJson: string): Package[] {
  try {
    return walkCargo(parseJson(metadataJson) as CargoMetadata);
  } catch {
    // Any shape other than cargo's (missing fields, wrong types) ends up here as a TypeError.
    throw new NoticesError("cargo metadata output is malformed");
  }
}

interface CargoMetadata {
  workspace_members: string[];
  packages: {
    id: string;
    name: string;
    version: string;
    license: string | null;
    license_file: string | null;
    manifest_path: string;
    targets: { kind: string[] }[];
  }[];
  resolve: { nodes: { id: string; deps: { pkg: string; dep_kinds: { kind: string | null }[] }[] }[] };
}

function walkCargo(meta: CargoMetadata): Package[] {
  const members = new Set(meta.workspace_members.values());
  const packages = new Map(meta.packages.map((p) => [p.id, p]));
  const procMacros = new Set(meta.packages.filter((p) => p.targets.some((t) => t.kind.includes("proc-macro"))).map((p) => p.id));
  const deps = new Map(
    meta.resolve.nodes.map((node) => [node.id, node.deps.filter((d) => d.dep_kinds.some((k) => k.kind === null)).map((d) => d.pkg)]),
  );
  const seen = new Set<string>();
  const queue = [...members];
  while (queue.length > 0) {
    for (const dep of deps.get(queue.pop() as string) as string[]) {
      if (seen.has(dep) || members.has(dep) || procMacros.has(dep)) continue;
      seen.add(dep);
      queue.push(dep);
    }
  }
  return sortPackages(
    [...seen].map((id) => {
      const p = packages.get(id) as CargoMetadata["packages"][number];
      return {
        name: p.name,
        version: p.version,
        licence: p.license ?? (p.license_file ? `SEE LICENSE IN ${p.license_file}` : undefined),
        dir: dirname(p.manifest_path),
        source: "crates.io",
      };
    }),
  );
}

// ---- npm ---------------------------------------------------------------------

const npmLicence = (manifest: Record<string, unknown>): string | undefined => {
  const { license, licenses } = manifest;
  if (typeof license === "string") return license === "" ? undefined : license;
  if (isObject(license) && typeof license.type === "string") return license.type;
  if (Array.isArray(licenses)) {
    const types = licenses.map((l) => (isObject(l) ? l.type : undefined));
    if (types.length > 0 && types.every((t) => typeof t === "string")) return types.join(" OR ");
  }
  return undefined;
};

/** Packages reached through the runtime `dependencies` of the root package and its workspaces (dev tools aren't shipped). */
export function npmPackages(ctx: Context): { packages: Package[]; problems: string[] } {
  const { ports, root } = ctx;
  const problems: string[] = [];
  const relative = (path: string) => (path.startsWith(`${root}/`) ? path.slice(root.length + 1) : path);
  const readManifest = (dir: string) => {
    const path = `${dir}/package.json`;
    // Only read after an exists check; a file gone since then reads as invalid.
    const manifest = parseJson(ports.readText(path) as string);
    if (isObject(manifest)) return manifest;
    problems.push(`${relative(path)} is not a valid package.json`);
    return undefined;
  };
  /** Node's lookup: node_modules/<name> in the folder and each ancestor, following symlinks. */
  const resolve = (name: string, from: string) => {
    for (let dir = from; ; dir = dirname(dir)) {
      const candidate = `${dir.replace(/[\\/]$/, "")}/node_modules/${name}`; // "/" and "C:\\" already end in a separator
      if (ports.exists(`${candidate}/package.json`)) return ports.realPath(candidate);
      if (dirname(dir) === dir) return undefined;
    }
  };

  if (!ports.exists(`${root}/package.json`)) return { packages: [], problems };
  const rootManifest = readManifest(root);
  const workspaces = Array.isArray(rootManifest?.workspaces) ? rootManifest.workspaces.filter((w) => typeof w === "string") : [];
  const workspaceDirs = [
    root,
    ...workspaces.flatMap((pattern) =>
      pattern.endsWith("/*")
        ? ports
            .listDir(`${root}/${pattern.slice(0, -2)}`)
            .sort()
            .map((entry) => `${root}/${pattern.slice(0, -2)}/${entry}`)
        : [`${root}/${pattern}`],
    ),
  ].filter((dir) => ports.exists(`${dir}/package.json`));

  const found = new Map<string, Package>();
  const visit = (dir: string, manifest: Record<string, unknown>) => {
    const dependencies = isObject(manifest.dependencies) ? Object.keys(manifest.dependencies) : [];
    for (const name of dependencies) {
      const target = resolve(name, dir);
      if (target === undefined) {
        problems.push(`${name} (needed by ${relative(`${dir}/package.json`)}) is not installed; run \`bun install\``);
        continue;
      }
      if (found.has(target) || !/[\\/]node_modules[\\/]/.test(target)) continue; // Seen already, or a workspace package.
      const dependency = readManifest(target);
      if (dependency === undefined) continue;
      found.set(target, { name, version: String(dependency.version), licence: npmLicence(dependency), dir: target, source: "npm" });
      visit(target, dependency);
    }
  };
  for (const dir of workspaceDirs) {
    const manifest = dir === root ? rootManifest : readManifest(dir);
    if (manifest !== undefined) visit(dir, manifest);
  }
  return { packages: sortPackages([...found.values()]), problems };
}

// ---- Rendering ---------------------------------------------------------------

const sortPackages = (packages: Package[]) =>
  packages.sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version) || a.source.localeCompare(b.source));

const LICENCE_FILE = /^(?:licen[cs]e|copying|notice)(?:[-._][\w.-]*)?$/i;
const RULE = "=".repeat(80);

const HEADER = [
  "THIRD-PARTY SOFTWARE NOTICES",
  "",
  "notcho distributes the third-party software below, each under the licence shown.",
  "Generated from the Cargo and npm dependency trees and the app's Swift packages by `bun run format`; don't edit it by hand.",
  "Development-only tools (test runners, linters, benchmarks) are not distributed and are not listed.",
  "",
  "",
].join("\n");

/** The THIRD_PARTY_NOTICES text: every package once, by name, with the licence texts it ships. */
export function renderNotices(packages: readonly Package[], ports: Ports): string {
  const unique = new Map(packages.map((p) => [`${p.source} ${p.name} ${p.version}`, p]));
  if (unique.size === 0) return `${HEADER}No third-party software is distributed yet.\n`;
  const entries = sortPackages([...unique.values()]).map((p) => {
    const files = ports
      .listDir(p.dir)
      .filter((name) => LICENCE_FILE.test(name))
      .sort();
    const texts = files.map(
      (name) => `\n--- ${name} ---\n${(ports.readText(`${p.dir}/${name}`) ?? "").replaceAll("\r\n", "\n").trimEnd()}\n`,
    );
    return `${RULE}\n${p.name} ${p.version} (${p.source})\nLicence: ${p.licence ?? "(none)"}\n${
      texts.length > 0 ? texts.join("") : "\n(The package ships no licence file; see the licence above.)\n"
    }`;
  });
  return `${HEADER}${entries.join("\n")}`;
}

// ---- Swift packages ------------------------------------------------------------

/** The app's XcodeGen spec, whose remote packages ship inside it. */
const PROJECT_YML = "hosts/macos/project.yml";
/** Each remote Swift package's licence: its SPDX expression in `SPDX` and its licence files, vendored, since SwiftPM fetches the package only when Xcode builds. */
const SWIFT_LICENCES = "hosts/macos/licences";

/** The app's remote Swift packages, each at the `exactVersion` project.yml pins (local ones are notcho's own). */
export function swiftPackages(ctx: Context): Package[] {
  const spec = ctx.ports.readText(`${ctx.root}/${PROJECT_YML}`) ?? "";
  return [...spec.matchAll(/^ {2}([\w-]+):\n {4}url: \S+\n {4}exactVersion: "?([^"\s]+)"?$/gm)].map(([, name, version]) => {
    const dir = `${ctx.root}/${SWIFT_LICENCES}/${name}`;
    return { name: name as string, version: version as string, licence: ctx.ports.readText(`${dir}/SPDX`)?.trim(), dir, source: "swiftpm" };
  });
}

// ---- Collecting and checking -------------------------------------------------

/** The notices for the whole repository, and every licence problem that should fail the build. */
export function collectNotices(ctx: Context): { text: string; problems: string[] } {
  const problems: string[] = [];
  const packages: Package[] = [];
  if (ctx.ports.exists(`${ctx.root}/Cargo.toml`)) {
    for (const target of SHIPPED_TARGETS) {
      const args = ["metadata", "--format-version", "1", "--locked", "--filter-platform", target];
      const result = ctx.ports.exec("cargo", args, { cwd: ctx.root, capture: true });
      if (result.code !== 0) {
        problems.push(`cargo metadata failed (exit ${result.code})`);
        break;
      }
      try {
        packages.push(...cargoPackages(result.stdout));
      } catch (error) {
        problems.push((error as NoticesError).message); // cargoPackages only throws NoticesError.
        break;
      }
    }
  }
  const npm = npmPackages(ctx);
  problems.push(...npm.problems);
  packages.push(...npm.packages, ...swiftPackages(ctx));

  const unique = new Map(packages.map((p) => [`${p.source} ${p.name} ${p.version}`, p]));
  for (const p of sortPackages([...unique.values()])) {
    const label = `${p.name} ${p.version} (${p.source})`;
    if (p.licence === undefined) {
      problems.push(`${label} has no licence field`);
      continue;
    }
    const kind = classifyLicence(p.licence);
    if (kind === "invalid") problems.push(`${label} has an unreadable licence expression "${p.licence}"`);
    else if (kind === "copyleft" && !Object.hasOwn(ctx.config.copyleftAllowed, p.name)) {
      problems.push(
        `${label} is under a copyleft licence (${p.licence}); add it to "copyleftAllowed" in gates.config.json with a reason if that is intended`,
      );
    }
  }
  return { text: renderNotices(packages, ctx.ports), problems };
}

const reportProblems = (ctx: Context, problems: readonly string[]) => {
  for (const problem of problems) ctx.ports.log(`✗ ${problem}`);
  return problems.length === 0;
};

/** Keeps THIRD_PARTY_NOTICES current and fails on dependencies without a licence or under copyleft terms. */
export const noticesLinter: Linter = {
  name: "notices",
  matches: (path) =>
    /^(?:Cargo\.lock|bun\.lock|THIRD_PARTY_NOTICES|gates\.config\.json|hosts\/macos\/project\.yml|hosts\/macos\/licences\/.*)$|(?:^|\/)(?:Cargo\.toml|package\.json)$/.test(
      path,
    ),
  skipReason: (ctx) =>
    ctx.ports.exists(`${ctx.root}/Cargo.toml`) || ctx.ports.exists(`${ctx.root}/package.json`) ? null : "no Cargo.toml or package.json",
  // The notices depend on the whole dependency tree, so staged files only decide whether this runs.
  check: () => [
    (ctx) => {
      const { text, problems } = collectNotices(ctx);
      const current = ctx.ports.readText(`${ctx.root}/${NOTICES_FILE}`) === text;
      if (!current) ctx.ports.log(`✗ ${NOTICES_FILE} is out of date; run \`bun run format\``);
      return reportProblems(ctx, problems) && current;
    },
  ],
  fix: () => [
    (ctx) => {
      const { text, problems } = collectNotices(ctx);
      if (!reportProblems(ctx, problems)) return false;
      ctx.ports.writeText(`${ctx.root}/${NOTICES_FILE}`, text);
      return true;
    },
  ],
};
