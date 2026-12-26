import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import type { Target } from "@notcho/test/environment";
import { type Zippable, zipSync } from "fflate";
import { AppLink, developerFile, openApp } from "./app.ts";
import { targetOf } from "./build.ts";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import {
  DISTRIBUTE_FLAGS,
  type Distribution,
  distributionOf,
  distributionProblem,
  makeDmg,
  notarize,
  type Shipping,
  sign,
  writeAppcast,
} from "./distribute.ts";
import { nativeNotcho } from "./native.ts";
import { isWindowsReserved, pack } from "./pack.ts";
import type { Ports } from "./ports.ts";
import { inProject, OUT_DIR, PACKAGED_MANIFEST } from "./project.ts";
import { type AppOs, appTemplate, LINKS, TEMPLATES, templateLinks } from "./template.ts";

// `notcho build --app` (spec §15.8, §18): the plugin, packed, inside a copy of the host template
// (@notcho/app-macos), branded with the manifest's `app` section; `notcho dev --standalone` runs a development build of it.
// `--os windows` and `--os linux` make a folder from @notcho/app-windows or @notcho/app-linux instead, zipped.

const TITLE = "notcho build --app";
const DEV = "notcho dev";
/** The single-app config the host reads from `Contents/Resources` (spec §15.8). */
const APP_CONFIG = "notcho-app.json";
/** The icon of an app whose manifest names none: a square PNG of 1024 px, shipped in @notcho/cli. */
export const PLACEHOLDER_ICON = fileURLToPath(new URL("../assets/app-icon.png", import.meta.url));

/** The `app` section with its defaults applied, as the native `notcho app-info` prints it (Rust's `Manifest::app()`). */
export interface AppInfo {
  name: string;
  bundleId: string;
  /** A PNG under assets/, or null for the placeholder. */
  icon: string | null;
  version: string;
  copyright: string | null;
  /** `LSApplicationCategoryType` without `public.app-category.`. */
  category: string;
  minimumSystemVersion: string;
  /** The Sparkle 2 feed the app updates from, or null when it doesn't update itself. */
  updates: { feedUrl: string; publicKey: string } | null;
}

/** `build` with `--app`, which also makes the standalone app. */
export function withApp(build: Command, ports: Ports): Command {
  return {
    ...build,
    flags: {
      ...build.flags,
      "--app": "also pack the plugin into its standalone macOS app, dist/<app name>.app",
      "--os <os>": "the OS --app makes the app for: macos (the default), windows or linux, as a folder with the executable, zipped",
      ...DISTRIBUTE_FLAGS,
    },
    run: (invocation) => {
      const { flags } = invocation;
      const distribution = distributionOf(invocation, ports.cwd);
      const json = flags.has("--app") && flags.has("--json") ? "--app doesn't print JSON: leave out --json" : undefined;
      const os = invocation.values?.get("--os") ?? "macos";
      const usage = "usage" in distribution ? distribution.usage : (json ?? osUsage(invocation, os));
      if (usage !== undefined) {
        ports.err(`notcho build: ${usage}`);
        return Promise.resolve(EXIT.usage);
      }
      if (!flags.has("--app")) return build.run(invocation);
      if (os !== "macos") return buildFolder(invocation.project, ports, targetOf(invocation), os as AppOs);
      return buildApp(invocation.project, ports, targetOf(invocation), distribution as Distribution);
    },
  };
}

/** What is wrong with `--os` (`os`, macos when not given), or undefined. */
function osUsage({ flags, values }: Parameters<Command["run"]>[0], os: string): string | undefined {
  const given = (flag: string) => flags.has(flag) || values?.has(flag) === true;
  if (given("--os") && !flags.has("--app")) return "--os is for --app: add --app";
  if (!Object.hasOwn(TEMPLATES, os)) return `--os is macos, windows or linux, not ${os}`;
  if (os === "macos") return undefined;
  const named = Object.keys(DISTRIBUTE_FLAGS).map((usage) => usage.split(" ")[0] as string);
  const macOnly = named.find(given);
  return macOnly === undefined ? undefined : `${macOnly} is for a macOS app: leave it out with --os ${os}`;
}

/**
 * `--os windows` or `linux` (spec §15.8): `dist/<app name>-<os>`, a copy of the OS's template folder with its executable
 * named for the app, the single-app config, the packed plugin and the icon beside it, and that folder zipped. Signing and
 * the OS's installers are the packaging's (NOT-438, NOT-447).
 */
async function buildFolder(project: string, ports: Ports, target: Target, os: AppOs): Promise<number> {
  const say = (line: string) => ports.out(`${TITLE}: ${line}`);
  const fail = (message: string) => {
    ports.err(`${TITLE}: ${message}`);
    return EXIT.failure;
  };
  const prepared = await prepare(project, ports, target, fail);
  if (typeof prepared === "number") return prepared;
  const { app, plugin, icon, file } = prepared;
  const template = await appTemplate(ports, os);
  if ("error" in template) return fail(template.error);
  const output = `${OUT_DIR}/${file}-${os}`;
  const folder = inProject(project, output);
  const zip = `${folder}.zip`;
  const replacing = ports.exists(folder) || ports.exists(zip);
  ports.remove(folder);
  ports.copy(join(template.path, TEMPLATES[os].app), folder);
  const shipped = TEMPLATES[os].executable.slice(TEMPLATES[os].app.length + 1);
  const named = os === "windows" ? `${file}.exe` : file;
  // An app named notcho keeps the file as it is: Windows' names ignore case.
  const executable = named.toLowerCase() === shipped.toLowerCase() ? shipped : named;
  if (executable !== shipped) {
    ports.copy(join(folder, shipped), join(folder, executable));
    ports.remove(join(folder, shipped));
  }
  ports.writeBytes(join(folder, "Plugins", plugin), ports.readBytes(inProject(project, plugin)) as Uint8Array);
  ports.writeText(join(folder, APP_CONFIG), `${JSON.stringify({ plugin: `Plugins/${plugin}`, app }, null, 2)}\n`);
  ports.writeBytes(join(folder, "icon.png"), icon);
  // A Unix mode in each entry's external attributes, so unzip keeps the executable bit.
  const zipped: Zippable = {};
  for (const path of files(ports, folder)) {
    const name = relative(folder, path).split(/[\\/]/).join("/");
    const mode = os === "linux" && name === executable ? 0o100755 : 0o100644;
    zipped[`${file}/${name}`] = [ports.readBytes(path) as Uint8Array, { os: 3, attrs: mode << 16 }];
  }
  ports.writeBytes(zip, zipSync(zipped));
  if (os === "windows") say(`not signed: sign ${executable} with your Authenticode certificate before you ship it`);
  say(`${replacing ? "replaced" : "wrote"} ${output} and ${output}.zip`);
  return EXIT.ok;
}

/** The files under `dir`, in its folders too. */
const files = (ports: Ports, dir: string): string[] =>
  ports.list(dir).flatMap(({ name, kind }) => (kind === "directory" ? files(ports, join(dir, name)) : [join(dir, name)]));

async function buildApp(project: string, ports: Ports, target: Target, distribution: Distribution): Promise<number> {
  const say = (line: string) => ports.out(`${TITLE}: ${line}`);
  const fail = (message: string) => {
    ports.err(`${TITLE}: ${message}`);
    return EXIT.failure;
  };
  const problem = await distributionProblem(ports, distribution);
  if (problem !== undefined) return fail(problem);
  const built = await assemble(project, ports, target, fail, false);
  if (typeof built === "number") return built;
  const { output, bundle, file, app } = built;
  if (distribution.appcast && app.updates === null) {
    return fail("--appcast is the feed of app.updates, which notcho.json doesn't have: add its feedUrl and publicKey");
  }
  const wrote = `${built.replacing ? "replaced" : "wrote"} ${output}`;
  if (ports.platform !== "darwin") {
    say(`not signed: codesign runs on macOS only, so sign ${output} on a Mac before it runs`);
    say(wrote);
    return EXIT.ok;
  }
  const shipping: Shipping = { ports, project, say, fail };
  const { identity = "-", notary, dmg } = distribution;
  const unsigned = await sign(shipping, bundle, identity, built.entitlements);
  if (built.temp !== undefined) ports.remove(built.temp);
  if (unsigned !== undefined) return unsigned;
  if (identity !== "-") say(`signed ${output} as "${identity}"`);
  say(wrote);
  let shipped = { path: bundle, shown: output };
  if (dmg) {
    shipped = { path: inProject(project, `${OUT_DIR}/${file}.dmg`), shown: `${OUT_DIR}/${file}.dmg` };
    const unmade = await makeDmg(shipping, bundle, shipped.path, file, shipped.shown);
    if (unmade !== undefined) return unmade;
    const unsignedDmg = identity === "-" ? undefined : await sign(shipping, shipped.path, identity);
    if (unsignedDmg !== undefined) return unsignedDmg;
    say(`wrote ${shipped.shown}`);
  }
  if (notary !== undefined) {
    const unnotarized = await notarize(shipping, shipped.path, shipped.shown, notary);
    if (unnotarized !== undefined) return unnotarized;
  }
  if (!distribution.appcast) return EXIT.ok;
  // Last: stapling the ticket changes the DMG the signature is of.
  const feed = { ...app, feedUrl: (app.updates as NonNullable<AppInfo["updates"]>).feedUrl };
  const appcast = { path: inProject(project, `${OUT_DIR}/appcast.xml`), shown: `${OUT_DIR}/appcast.xml` };
  return (await writeAppcast(shipping, feed, { path: shipped.path, file: `${file}.dmg` }, appcast)) ?? EXIT.ok;
}

/** An assembled, unsigned app: its fields, where it is, and the template's entitlements to sign it with. */
interface Assembled {
  app: AppInfo;
  /** The app's file name, without `.app`. */
  file: string;
  /** Project-relative, as the output names it. */
  output: string;
  bundle: string;
  replacing: boolean;
  entitlements: string;
  /** The temporary folder the entitlements are in, to delete once the app is signed. */
  temp?: string;
}

/** The plugin packed, the app's fields, its icon and its file name, for an app of any OS; or `fail`'s code. */
async function prepare(
  project: string,
  ports: Ports,
  target: Target,
  fail: (message: string) => number,
): Promise<{ app: AppInfo; plugin: string; icon: Uint8Array; file: string } | number> {
  const packed = await pack(project, ports, target);
  if (packed !== EXIT.ok) return packed;
  const manifest = inProject(project, PACKAGED_MANIFEST);
  // A successful pack wrote a valid manifest, so the id and version are safe in a file name.
  const { id, version } = JSON.parse(ports.readText(manifest) as string) as Record<string, string>;
  const plugin = `${id}-${version}.notchoplugin`;

  const native = nativeNotcho(ports);
  if ("error" in native) return fail(`the app's fields come from the native notcho: ${native.error}`);
  const info = await ports.run(native.path, ["app-info", manifest], project);
  if (info.code !== 0) return fail(info.stderr.trim().replace(/^notcho: /, ""));
  const app = JSON.parse(info.stdout) as AppInfo;
  const icon = ports.readBytes(app.icon === null ? PLACEHOLDER_ICON : inProject(project, app.icon));
  if (icon === undefined) return fail(`the app's icon, ${app.icon}, isn't there`);
  const file = app.name.replace(/[/\\:<>"|?*\p{Cc}]/gu, "-");
  if (isWindowsReserved(file)) {
    return fail(`the app can't be named ${JSON.stringify(app.name)}: a reserved file name on Windows; set another app.name in notcho.json`);
  }
  return { app, plugin, icon, file };
}

/** Packs the plugin and assembles its macOS app from the template, a development build (§15.8) with `development`; or `fail`'s code. */
async function assemble(
  project: string,
  ports: Ports,
  target: Target,
  fail: (message: string) => number,
  development: boolean,
): Promise<Assembled | number> {
  const prepared = await prepare(project, ports, target, fail);
  if (typeof prepared === "number") return prepared;
  const { app, plugin, icon, file } = prepared;
  const template = await appTemplate(ports);
  if ("error" in template) return fail(template.error);

  const output = `${OUT_DIR}/${file}.app`;
  const bundle = inProject(project, output);
  const replacing = ports.exists(bundle);
  const links = templateLinks(ports, template.path);
  if ("error" in links) return fail(links.error);
  ports.remove(bundle);
  ports.copy(join(template.path, "notcho.app"), bundle);
  for (const [link, target] of links) {
    try {
      ports.link(target, join(bundle, ...link.split("/")));
    } catch (error) {
      ports.remove(bundle);
      return fail(
        `couldn't make the symlink ${output}/${link} that the template's ${LINKS} lists (${(error as Error).message}); ` +
          "on Windows, turn on Developer Mode, which allows symlinks",
      );
    }
  }
  const resources = join(bundle, "Contents", "Resources");
  const plist = join(bundle, "Contents", "Info.plist");
  ports.writeText(plist, infoPlist(ports.readText(plist) as string, app));
  ports.writeBytes(join(resources, "AppIcon.icns"), icns(icon));
  ports.writeBytes(join(resources, "Plugins", plugin), ports.readBytes(inProject(project, plugin)) as Uint8Array);
  const config = { plugin: `Plugins/${plugin}`, app, ...(development && { development }) };
  ports.writeText(join(resources, APP_CONFIG), `${JSON.stringify(config, null, 2)}\n`);
  const entitlements = join(template.path, "notcho.entitlements");
  const assembled = { app, file, output, bundle, replacing, entitlements };
  // A release build that updates itself lets Sparkle's installer reach it (Sparkle's sandboxing guide), when it is signed
  // (on a Mac); a development build never updates.
  if (app.updates === null || development || ports.platform !== "darwin") return assembled;
  const temp = ports.makeTempDir("notcho-entitlements-");
  const xml = ports.readText(entitlements) as string;
  const end = xml.lastIndexOf("</dict>");
  const names = ["spks", "spki"].map((suffix) => `\t\t<string>${app.bundleId}-${suffix}</string>\n`).join("");
  const key = "\t<key>com.apple.security.temporary-exception.mach-lookup.global-name</key>\n";
  const updating = join(temp, "notcho.entitlements");
  ports.writeText(updating, `${xml.slice(0, end)}${key}\t<array>\n${names}\t</array>\n${xml.slice(end)}`);
  return { ...assembled, entitlements: updating, temp };
}

/** How often `notcho dev --standalone` tries the app's developer connection while it isn't on yet. */
export const RETRY_MS = 500;

/**
 * `notcho dev --standalone` (§18): packs the plugin into a development build of its app (§15.8), signs it ad hoc, opens it
 * and connects to its developer connection, waiting (until Ctrl-C, which ends with 0) while it is off; or the exit code.
 */
export async function connectStandalone(project: string, ports: Ports, target: Target): Promise<AppLink | number> {
  const say = (line: string) => ports.out(`${DEV}: ${line}`);
  const fail = (message: string) => {
    ports.err(`${DEV}: ${message}`);
    return EXIT.failure;
  };
  if (ports.platform !== "darwin") return fail("--standalone runs the plugin in its macOS app, so it runs on macOS only");
  const built = await assemble(project, ports, target, fail, true);
  if (typeof built === "number") return built;
  const unsigned = await sign({ ports, project, say, fail }, built.bundle, "-", built.entitlements);
  if (unsigned !== undefined) return unsigned;
  const opened = await ports.run("open", [built.bundle], project);
  if (opened.code !== 0) return fail(`couldn't open ${built.output}: ${opened.stderr.trim()}`);
  const { name, bundleId } = built.app;
  say(`opened ${built.output}, a development build`);
  const interrupted = ports.interrupted().then(() => false);
  for (let tries = 0; ; tries++) {
    const file = developerFile(ports, bundleId);
    const socket = file === undefined ? undefined : await openApp(ports, file);
    // A stale file (an earlier run's) or a listener not up yet is turned away: try again until the app is ready.
    if (socket !== undefined && typeof socket !== "string") return new AppLink(socket, ports, name);
    if (tries === 0) say(`waiting for ${name}'s developer connection: turn on Developer Mode in its menu bar item's menu`);
    let cancel = () => {};
    const again = new Promise<boolean>((resolve) => (cancel = ports.after(RETRY_MS, () => resolve(true))));
    if (!(await Promise.race([again, interrupted]))) {
      cancel();
      return EXIT.ok;
    }
  }
}

/**
 * The template's XML Info.plist with the app's name, bundle id, version, copyright, category, minimum macOS and icon, and
 * its Sparkle feed and key with the installer Sparkle needs in the App Sandbox, when it updates itself.
 */
export function infoPlist(xml: string, app: AppInfo): string {
  const values: Record<string, string | boolean | null> = {
    CFBundleName: app.name,
    CFBundleDisplayName: app.name,
    CFBundleIdentifier: app.bundleId,
    CFBundleShortVersionString: app.version,
    CFBundleVersion: app.version,
    NSHumanReadableCopyright: app.copyright,
    LSApplicationCategoryType: `public.app-category.${app.category}`,
    LSMinimumSystemVersion: app.minimumSystemVersion,
    CFBundleIconFile: "AppIcon",
    SUFeedURL: app.updates?.feedUrl ?? null,
    SUPublicEDKey: app.updates?.publicKey ?? null,
    SUEnableInstallerLauncherService: app.updates === null ? null : true,
  };
  let out = xml;
  for (const [key, value] of Object.entries(values)) {
    // Each key goes once, at the end of the top-level dict, whatever the template had.
    out = out.replace(new RegExp(`\\s*<key>${key}</key>\\s*(?:<string>[^<]*</string>|<true/>|<false/>)`), "");
    if (value === null) continue;
    const end = out.lastIndexOf("</dict>");
    const element = typeof value === "boolean" ? `<${value}/>` : `<string>${escapeXml(value)}</string>`;
    out = `${out.slice(0, end)}\t<key>${key}</key>\n\t${element}\n${out.slice(end)}`;
  }
  return out;
}

const escapeXml = (text: string) => text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");

/**
 * An .icns holding `png` as its 1024 px image (`ic10`), which macOS scales for every smaller size; written byte by byte so
 * it is made on any OS. shortcut: one size only, so small sizes are scaled at run time; add ic07–ic09 if they look soft.
 */
export function icns(png: Uint8Array): Uint8Array {
  const out = new Uint8Array(16 + png.length);
  const view = new DataView(out.buffer);
  out.set(new TextEncoder().encode("icns"), 0);
  view.setUint32(4, out.length);
  out.set(new TextEncoder().encode("ic10"), 8);
  view.setUint32(12, 8 + png.length);
  out.set(png, 16);
  return out;
}
