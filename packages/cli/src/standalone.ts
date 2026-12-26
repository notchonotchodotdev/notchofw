import { join } from "node:path";
import { fileURLToPath } from "node:url";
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
} from "./distribute.ts";
import { nativeNotcho } from "./native.ts";
import { pack } from "./pack.ts";
import type { Ports } from "./ports.ts";
import { inProject, OUT_DIR, PACKAGED_MANIFEST } from "./project.ts";
import { appTemplate } from "./template.ts";

// `notcho build --app` (spec §15.8, §18): the plugin, packed, inside a copy of the host template
// (@notcho/app-macos), branded with the manifest's `app` section.

const TITLE = "notcho build --app";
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
}

/** `build` with `--app`, which also makes the standalone app. */
export function withApp(build: Command, ports: Ports): Command {
  return {
    ...build,
    flags: { ...build.flags, "--app": "also pack the plugin into its standalone macOS app, dist/<app name>.app", ...DISTRIBUTE_FLAGS },
    run: (invocation) => {
      const { flags } = invocation;
      const distribution = distributionOf(invocation, ports.cwd);
      const json = flags.has("--app") && flags.has("--json") ? "--app doesn't print JSON: leave out --json" : undefined;
      const usage = "usage" in distribution ? distribution.usage : json;
      if (usage !== undefined) {
        ports.err(`notcho build: ${usage}`);
        return Promise.resolve(EXIT.usage);
      }
      if (!flags.has("--app")) return build.run(invocation);
      return buildApp(invocation.project, ports, targetOf(invocation), distribution as Distribution);
    },
  };
}

async function buildApp(project: string, ports: Ports, target: ReturnType<typeof targetOf>, distribution: Distribution): Promise<number> {
  const fail = (message: string) => {
    ports.err(`${TITLE}: ${message}`);
    return EXIT.failure;
  };
  const problem = await distributionProblem(ports, distribution);
  if (problem !== undefined) return fail(problem);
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
  const template = await appTemplate(ports);
  if ("error" in template) return fail(template.error);

  const file = app.name.replace(/[/\\:]/g, "-");
  const output = `${OUT_DIR}/${file}.app`;
  const bundle = inProject(project, output);
  const replacing = ports.exists(bundle);
  ports.remove(bundle);
  ports.copy(join(template.path, "notcho.app"), bundle);
  const resources = join(bundle, "Contents", "Resources");
  const plist = join(bundle, "Contents", "Info.plist");
  ports.writeText(plist, infoPlist(ports.readText(plist) as string, app));
  ports.writeBytes(join(resources, "AppIcon.icns"), icns(icon));
  ports.writeBytes(join(resources, "Plugins", plugin), ports.readBytes(inProject(project, plugin)) as Uint8Array);
  ports.writeText(join(resources, APP_CONFIG), `${JSON.stringify({ plugin: `Plugins/${plugin}`, app }, null, 2)}\n`);

  const say = (line: string) => ports.out(`${TITLE}: ${line}`);
  const wrote = `${replacing ? "replaced" : "wrote"} ${output}`;
  if (ports.platform !== "darwin") {
    say(`not signed: codesign runs on macOS only, so sign ${output} on a Mac before it runs`);
    say(wrote);
    return EXIT.ok;
  }
  const shipping: Shipping = { ports, project, say, fail };
  const { identity = "-", notary, dmg } = distribution;
  const unsigned = await sign(shipping, bundle, identity, join(template.path, "notcho.entitlements"));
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
  if (notary === undefined) return EXIT.ok;
  return (await notarize(shipping, shipped.path, shipped.shown, notary)) ?? EXIT.ok;
}

/** The template's XML Info.plist with the app's name, bundle id, version, copyright, category, minimum macOS and icon. */
export function infoPlist(xml: string, app: AppInfo): string {
  const values: Record<string, string | null> = {
    CFBundleName: app.name,
    CFBundleDisplayName: app.name,
    CFBundleIdentifier: app.bundleId,
    CFBundleShortVersionString: app.version,
    CFBundleVersion: app.version,
    NSHumanReadableCopyright: app.copyright,
    LSApplicationCategoryType: `public.app-category.${app.category}`,
    LSMinimumSystemVersion: app.minimumSystemVersion,
    CFBundleIconFile: "AppIcon",
  };
  let out = xml;
  for (const [key, value] of Object.entries(values)) {
    // Each key goes once, at the end of the top-level dict, whatever the template had.
    out = out.replace(new RegExp(`\\s*<key>${key}</key>\\s*<string>[^<]*</string>`), "");
    if (value === null) continue;
    const end = out.lastIndexOf("</dict>");
    out = `${out.slice(0, end)}\t<key>${key}</key>\n\t<string>${escapeXml(value)}</string>\n${out.slice(end)}`;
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
