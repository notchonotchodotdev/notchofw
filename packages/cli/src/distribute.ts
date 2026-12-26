import { basename, isAbsolute, join } from "node:path";
import type { Invocation } from "./cli.ts";
import type { Ports } from "./ports.ts";
import { parseObject } from "./project.ts";

// `notcho build --app --sign … [--notarize …] [--dmg]` (spec §18): a standalone app signed with the developer's own
// Developer ID identity, notarized with their App Store Connect API key, in a DMG. notcho stores neither: the identity
// stays in their keychain and the key in its .p8 file. Apple's tools run through `Ports.run`, so tests fake them.

export const DISTRIBUTE_FLAGS = {
  "--sign <identity>": "sign the app with your Developer ID Application identity from your keychain, with a secure timestamp (macOS)",
  "--notarize": "notarize the app (or its DMG) with Apple and staple the ticket; needs --sign, --key-id, --issuer and --key",
  "--key-id <id>": "your App Store Connect API key's id, for --notarize",
  "--issuer <uuid>": "your App Store Connect API key's issuer id, for --notarize",
  "--key <path>": "your App Store Connect API key's .p8 file, for --notarize (notcho never stores it)",
  "--dmg": "also put the app in dist/<app name>.dmg (macOS)",
} as const;

const NOTARY_FLAGS = ["--key-id", "--issuer", "--key"] as const;

/** What the flags ask for beyond the ad hoc app. */
export interface Distribution {
  /** The Developer ID identity, or undefined to sign ad hoc. */
  identity: string | undefined;
  notary?: { keyId: string; issuer: string; key: string };
  dmg: boolean;
}

/** The distribution the flags ask for, or the usage error they make. */
export function distributionOf({ flags, values }: Invocation, cwd: string): Distribution | { usage: string } {
  const named = Object.keys(DISTRIBUTE_FLAGS).map((usage) => usage.split(" ")[0] as string);
  const given = named.filter((flag) => flags.has(flag) || values?.has(flag));
  if (!flags.has("--app") && given.length > 0) return { usage: `${given[0]} is for --app: add --app` };
  const identity = values?.get("--sign");
  if (!flags.has("--notarize")) {
    const stray = NOTARY_FLAGS.find((flag) => values?.has(flag));
    if (stray !== undefined) return { usage: `${stray} is for --notarize: add --notarize` };
    return { identity, dmg: flags.has("--dmg") };
  }
  if (identity === undefined) return { usage: "--notarize needs a Developer ID signature: add --sign <identity>" };
  const missing = NOTARY_FLAGS.filter((flag) => !values?.has(flag));
  if (missing.length > 0) return { usage: `--notarize needs ${missing.join(" and ")}, of your App Store Connect API key` };
  const [keyId, issuer, key] = NOTARY_FLAGS.map((flag) => values?.get(flag) as string) as [string, string, string];
  return { identity, notary: { keyId, issuer, key: isAbsolute(key) ? key : join(cwd, key) }, dmg: flags.has("--dmg") };
}

/** Why the distribution can't be made here (checked before building), or undefined. */
export async function distributionProblem(ports: Ports, { identity, notary, dmg }: Distribution): Promise<string | undefined> {
  if (identity === undefined && !dmg) return undefined;
  if (ports.platform !== "darwin") return "--sign, --notarize and --dmg use Apple's tools, so they run on macOS only";
  if (notary !== undefined && !ports.exists(notary.key)) return `--key: ${notary.key} isn't there`;
  if (identity === undefined) return undefined;
  const listed = await ports.run("security", ["find-identity", "-v", "-p", "codesigning"], ports.cwd);
  if (listed.code !== 0) return `couldn't list your signing identities: ${listed.stderr.trim()}`;
  // Each identity is a line `  1) <SHA-1> "<name>"`; codesign takes the hash or a part of the name.
  const found = listed.stdout.split("\n").some((line) => /^\s*\d+\)/.test(line) && line.includes(identity));
  if (found) return undefined;
  return (
    `no valid signing identity "${identity}" in your keychain; security find-identity -v -p codesigning lists yours ` +
    "(a Developer ID Application certificate comes from developer.apple.com/account)"
  );
}

/** Runs Apple's tools on the assembled app; `say` reports progress and `fail` an error, whose code it returns. */
export interface Shipping {
  ports: Ports;
  project: string;
  say: (line: string) => void;
  fail: (message: string) => number;
}

/** `codesign`s `path` (the app, with the hardened runtime and `entitlements`, or a DMG) as `identity`, "-" for ad hoc. */
export async function sign({ ports, project, fail }: Shipping, path: string, identity: string, entitlements?: string) {
  const runtime = entitlements === undefined ? [] : ["--options", "runtime"];
  const timestamp = identity === "-" ? [] : ["--timestamp"];
  const rest = entitlements === undefined ? [] : ["--entitlements", entitlements];
  const signed = await ports.run("codesign", ["--force", "--sign", identity, ...runtime, ...timestamp, ...rest, path], project);
  return signed.code === 0 ? undefined : fail(`codesign failed: ${signed.stderr.trim()}`);
}

/** Puts the app in a compressed DMG, `dmg`, named `volume` when mounted. shortcut: the app only, no Applications link to drag it to; add one if users ask. */
export async function makeDmg({ ports, project, fail }: Shipping, app: string, dmg: string, volume: string, shown: string) {
  const args = ["create", "-quiet", "-ov", "-volname", volume, "-srcfolder", app, "-fs", "HFS+", "-format", "UDZO", dmg];
  const made = await ports.run("hdiutil", args, project);
  return made.code === 0 ? undefined : fail(`hdiutil couldn't make ${shown}: ${made.stderr.trim()}`);
}

/**
 * Submits `path` (a DMG, or the app zipped) to Apple's notary service, waits for its verdict and staples the ticket to
 * it; a refusal prints Apple's log of why. `shown` is the path as the output names it.
 */
export async function notarize(shipping: Shipping, path: string, shown: string, notary: NonNullable<Distribution["notary"]>) {
  const { ports, project, say, fail } = shipping;
  const auth = ["--key", notary.key, "--key-id", notary.keyId, "--issuer", notary.issuer];
  say(`notarizing ${shown} with Apple, which takes a few minutes`);
  let upload = path;
  let temp: string | undefined;
  if (!path.endsWith(".dmg")) {
    temp = ports.makeTempDir("notcho-notarize-");
    upload = join(temp, `${basename(path, ".app")}.zip`);
    const zipped = await ports.run("ditto", ["-c", "-k", "--keepParent", path, upload], project);
    if (zipped.code !== 0) {
      ports.remove(temp);
      return fail(`ditto couldn't zip ${shown} for notarization: ${zipped.stderr.trim()}`);
    }
  }
  const submitted = await ports.run("xcrun", ["notarytool", "submit", upload, ...auth, "--wait", "--output-format", "json"], project);
  if (temp !== undefined) ports.remove(temp);
  const verdict = parseObject(submitted.stdout);
  if (typeof verdict?.id !== "string") return fail(`notarytool couldn't submit ${shown}: ${submitted.stderr.trim()}`);
  if (verdict.status !== "Accepted") {
    const why = `notarization failed (${verdict.status}, submission ${verdict.id})`;
    const log = await ports.run("xcrun", ["notarytool", "log", verdict.id, ...auth], project);
    if (log.code !== 0) return fail(`${why}; its log couldn't be fetched: ${log.stderr.trim()}`);
    const code = fail(`${why}; Apple's log:`);
    ports.err(log.stdout.trim());
    return code;
  }
  const stapled = await ports.run("xcrun", ["stapler", "staple", path], project);
  if (stapled.code !== 0) return fail(`stapler couldn't staple ${shown}: ${stapled.stderr.trim()}`);
  say(`notarized ${shown} and stapled its ticket`);
  return undefined;
}
