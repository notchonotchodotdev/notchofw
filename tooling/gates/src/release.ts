import type { Context } from "./suites.ts";

/** The npm packages a release publishes (spec §22), in publishing order: what a package depends on goes first. */
export const PUBLISHED = [
  "packaging/npm/darwin-arm64",
  "packaging/npm/darwin-x64",
  "packaging/npm/linux-arm64",
  "packaging/npm/linux-x64",
  "packaging/npm/win32-x64",
  "packaging/npm/app-macos",
  "packaging/npm/app-windows",
  "packaging/npm/app-linux",
  "packages/sdk",
  "packages/ui",
  "packages/testing",
  "packages/cli",
  "packages/create-notcho-app",
];

/** What every published package ships beside its own files (spec §22): the licences and the third-party notices. */
export const NOTICES = ["LICENSE-MIT", "LICENSE-APACHE", "THIRD_PARTY_NOTICES"];

/** Semver 2.0 without build metadata: the part of a `v*` tag after the `v`. */
const VERSION = /^(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/;
const DEPENDENCY_FIELDS = ["dependencies", "optionalDependencies", "peerDependencies", "devDependencies"];

/** A `workspace:` range as bun pack resolves it, with `version` as every workspace package's version. */
const resolveRange = (range: string, version: string) => {
  if (!range.startsWith("workspace:")) return range;
  const spec = range.slice("workspace:".length);
  return spec === "*" ? version : spec === "^" || spec === "~" ? `${spec}${version}` : spec;
};

/** The manifest as published: at `version`, not private, with no `workspace:` range left, and shipping the notices. */
export function stampManifest(manifest: Record<string, unknown>, version: string): Record<string, unknown> {
  const stamped: Record<string, unknown> = { ...manifest, version };
  delete stamped.private;
  const files = stamped.files as string[] | undefined;
  if (files !== undefined) stamped.files = [...files.filter((file) => !NOTICES.includes(file)), ...NOTICES];
  for (const field of DEPENDENCY_FIELDS) {
    const ranges = stamped[field] as Record<string, string> | undefined;
    if (ranges === undefined) continue;
    stamped[field] = Object.fromEntries(Object.entries(ranges).map(([name, range]) => [name, resolveRange(range, version)]));
  }
  return stamped;
}

/** The `version` line of Cargo.toml's `[workspace.package]`, which every crate inherits. */
const WORKSPACE_VERSION = /(^\[workspace\.package\]$(?:\n(?!\[).*)*?\nversion = )"[^"]*"/m;

/** Cargo.toml and Cargo.lock with the workspace's crates at `version`, so `cargo build --locked` still passes
 * and the native notcho and the core report it (spec §22); undefined when Cargo.toml has no workspace version. */
export function stampCrates(toml: string, lock: string, version: string): { toml: string; lock: string } | undefined {
  if (!WORKSPACE_VERSION.test(toml)) return undefined;
  // In the lock, the workspace's own crates are the packages without a `source`.
  const ownVersion = (block: string) =>
    block.startsWith("[[package]]") && !block.includes("\nsource = ")
      ? block.replace(/\nversion = "[^"]*"/, `\nversion = "${version}"`)
      : block;
  return { toml: toml.replace(WORKSPACE_VERSION, `$1"${version}"`), lock: lock.split("\n\n").map(ownVersion).join("\n\n") };
}

/** `stamp-release <version>`: stamps every published package.json and the crates for the release and copies the notices in; run in CI before building and packing. */
export function runStampRelease(ctx: Context, version: string): number {
  const { root, ports } = ctx;
  if (!VERSION.test(version)) {
    ports.log(`✗ ${JSON.stringify(version)} isn't a release version (<major>.<minor>.<patch>[-<prerelease>])`);
    return 1;
  }
  const cargo = [`${root}/Cargo.toml`, `${root}/Cargo.lock`];
  const paths = [...PUBLISHED.map((dir) => `${root}/${dir}/package.json`), ...NOTICES.map((name) => `${root}/${name}`), ...cargo];
  const texts = new Map(paths.map((path) => [path, ports.readText(path)]));
  const missing = paths.find((path) => texts.get(path) === undefined);
  if (missing !== undefined) {
    ports.log(`✗ ${missing} is missing`);
    return 1;
  }
  const crates = stampCrates(texts.get(cargo[0] as string) as string, texts.get(cargo[1] as string) as string, version);
  if (crates === undefined) {
    ports.log(`✗ ${cargo[0]} has no [workspace.package] version`);
    return 1;
  }
  for (const dir of PUBLISHED) {
    const path = `${root}/${dir}/package.json`;
    ports.writeText(path, `${JSON.stringify(stampManifest(JSON.parse(texts.get(path) as string), version), null, 2)}\n`);
    for (const name of NOTICES) ports.writeText(`${root}/${dir}/${name}`, texts.get(`${root}/${name}`) as string);
  }
  ports.writeText(cargo[0] as string, crates.toml);
  ports.writeText(cargo[1] as string, crates.lock);
  ports.log(`✓ stamped ${PUBLISHED.length} packages and the crates with ${version}`);
  return 0;
}
