import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { targetOf } from "./build.ts";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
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
    flags: { ...build.flags, "--app": "also pack the plugin into its standalone macOS app, dist/<app name>.app" },
    run: (invocation) => {
      if (!invocation.flags.has("--app")) return build.run(invocation);
      if (invocation.flags.has("--json")) {
        ports.err("notcho build: --app doesn't print JSON: leave out --json");
        return Promise.resolve(EXIT.usage);
      }
      return buildApp(invocation.project, ports, targetOf(invocation));
    },
  };
}

async function buildApp(project: string, ports: Ports, target: ReturnType<typeof targetOf>): Promise<number> {
  const fail = (message: string) => {
    ports.err(`${TITLE}: ${message}`);
    return EXIT.failure;
  };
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

  const output = `${OUT_DIR}/${app.name.replace(/[/\\:]/g, "-")}.app`;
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

  if (ports.platform !== "darwin") {
    ports.out(`${TITLE}: not signed: codesign runs on macOS only, so sign ${output} on a Mac before it runs`);
  } else {
    const entitlements = join(template.path, "notcho.entitlements");
    const signed = await ports.run(
      "codesign",
      ["--force", "--sign", "-", "--options", "runtime", "--entitlements", entitlements, bundle],
      project,
    );
    if (signed.code !== 0) return fail(`codesign failed: ${signed.stderr.trim()}`);
  }
  ports.out(`${TITLE}: ${replacing ? "replaced" : "wrote"} ${output}`);
  return EXIT.ok;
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
