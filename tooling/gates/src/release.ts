import type { Context } from "./suites.ts";

/** The npm packages a release publishes (spec §22), in publishing order: what a package depends on goes first. */
export const PUBLISHED = [
  "packaging/npm/darwin-arm64",
  "packaging/npm/darwin-x64",
  "packaging/npm/linux-arm64",
  "packaging/npm/linux-x64",
  "packaging/npm/win32-x64",
  "packages/sdk",
  "packages/ui",
  "packages/testing",
  "packages/cli",
  "packages/create-notcho-app",
];

/** Semver 2.0 without build metadata: the part of a `v*` tag after the `v`. */
const VERSION = /^(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/;
const DEPENDENCY_FIELDS = ["dependencies", "optionalDependencies", "peerDependencies", "devDependencies"];

/** A `workspace:` range as bun pack resolves it, with `version` as every workspace package's version. */
const resolveRange = (range: string, version: string) => {
  if (!range.startsWith("workspace:")) return range;
  const spec = range.slice("workspace:".length);
  return spec === "*" ? version : spec === "^" || spec === "~" ? `${spec}${version}` : spec;
};

/** The manifest as published: at `version`, not private, and with no `workspace:` range left. */
export function stampManifest(manifest: Record<string, unknown>, version: string): Record<string, unknown> {
  const stamped: Record<string, unknown> = { ...manifest, version };
  delete stamped.private;
  for (const field of DEPENDENCY_FIELDS) {
    const ranges = stamped[field] as Record<string, string> | undefined;
    if (ranges === undefined) continue;
    stamped[field] = Object.fromEntries(Object.entries(ranges).map(([name, range]) => [name, resolveRange(range, version)]));
  }
  return stamped;
}

/** `stamp-release <version>`: stamps every published package.json for the release; run in CI before packing. */
export function runStampRelease(ctx: Context, version: string): number {
  const { root, ports } = ctx;
  if (!VERSION.test(version)) {
    ports.log(`✗ ${JSON.stringify(version)} isn't a release version (<major>.<minor>.<patch>[-<prerelease>])`);
    return 1;
  }
  const paths = PUBLISHED.map((dir) => `${root}/${dir}/package.json`);
  const texts = paths.map((path) => ports.readText(path));
  const missing = paths.find((_, i) => texts[i] === undefined);
  if (missing !== undefined) {
    ports.log(`✗ ${missing} is missing`);
    return 1;
  }
  paths.forEach((path, i) => {
    ports.writeText(path, `${JSON.stringify(stampManifest(JSON.parse(texts[i] as string), version), null, 2)}\n`);
  });
  ports.log(`✓ stamped ${paths.length} packages with ${version}`);
  return 0;
}
