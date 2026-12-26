import { join } from "node:path";
import { checkBundle } from "./bundle.ts";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import { envFindings } from "./env.ts";
import type { Finding } from "./findings.ts";
import { checkTranslations } from "./locales.ts";
import { checkManifest } from "./manifest.ts";
import { assetProblem } from "./pack.ts";
import { checkPermissionUsage } from "./permissions.ts";
import type { Ports } from "./ports.ts";
import { BUNDLE, ENTRIES, findEntry, inProject, MANIFEST } from "./project.ts";
import type { Permission } from "./protocol.ts";
import { analyseSources } from "./sources.ts";

/**
 * Every check of `notcho validate` on a project whose build is in `out` (default: its dist/), in report order (§18);
 * without `withBundle`, those of the manifest and the sources only, for a build that stopped before bundling. `built`
 * is the manifest it checks instead of the project's notcho.json, and the file it is in: a flavor's, in dist/.
 */
export function validate(
  project: string,
  ports: Ports,
  out?: string,
  withBundle = true,
  built?: { text: string; file: string },
): Finding[] {
  const read = (path: string) => ports.readText(inProject(project, path));
  const manifest = checkManifest(built?.text ?? read(MANIFEST) ?? "");
  const located = built ? manifest.findings.map((f) => ({ ...f, file: built.file })) : manifest.findings;
  const findings = [...located, ...envFindings(project, ports)];
  if (manifest.icon !== undefined) {
    const problem = iconProblem(ports.readBytes(inProject(project, manifest.icon)));
    if (problem) findings.push({ level: "error", file: built?.file ?? MANIFEST, message: `app.icon: ${manifest.icon} ${problem}` });
  }

  // Findings name the bundle project-relative in dist/, else where it is.
  const name = out === undefined ? BUNDLE : join(out, "index.js");
  // Without the bundle, an empty one, which has nothing to report.
  const bundle = withBundle ? ports.readText(out === undefined ? inProject(project, BUNDLE) : name) : "";
  const checked = bundle === undefined ? undefined : checkBundle(bundle, name);
  if (checked === undefined) findings.push({ level: "error", file: name, message: "no bundle: run notcho build first" });
  else findings.push(...checked.findings);
  // The sources' analysis follows only packages built on the SDK; the bundle holds every package's fetch.
  const bundled: Permission[] = checked?.globals.has("fetch") ? ["network"] : [];

  const entry = findEntry(project, ports);
  if (entry === undefined) {
    findings.push({ level: "error", file: ENTRIES[0] as string, message: "no entry point: add src/index.tsx (or .ts, .jsx, .js)" });
  } else {
    const sources = analyseSources(project, inProject(project, entry), ports.readText);
    findings.push(...sources.findings);
    for (const { src, ...where } of sources.assets) {
      const problem = assetProblem(src);
      if (problem) findings.push({ level: "error", ...where, message: `${src} won't be packed: ${problem}` });
      else if (!ports.exists(inProject(project, src)))
        findings.push({ level: "error", ...where, message: `${src} is missing: an Image shows it` });
    }
    if (manifest.permissions) findings.push(...checkPermissionUsage(sources.uses, manifest.permissions, bundled));
    findings.push(...checkTranslations(project, ports, read(MANIFEST), sources.translations));
  }
  return findings;
}

const MIN_ICON_PX = 1024;
const PNG_SIGNATURE = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

/** What is wrong with the app icon's bytes: none, not a PNG, or not a square of at least 1024 px. */
function iconProblem(data: Uint8Array | undefined): string | undefined {
  if (data === undefined) return "is missing";
  // A PNG starts with its signature, then the IHDR chunk: length, type, width and height, big-endian.
  const isPng =
    data.length >= 24 && PNG_SIGNATURE.every((b, i) => data[i] === b) && new TextDecoder().decode(data.subarray(12, 16)) === "IHDR";
  if (!isPng) return "is not a PNG image";
  const view = new DataView(data.buffer, data.byteOffset);
  const [width, height] = [view.getUint32(16), view.getUint32(20)];
  if (width === height && width >= MIN_ICON_PX) return undefined;
  return `is ${width} × ${height} px; an app icon is a square PNG of at least ${MIN_ICON_PX} × ${MIN_ICON_PX} px`;
}

const count = (n: number, noun: string) => `${n} ${noun}${n === 1 ? "" : "s"}`;
const where = (f: Finding) => {
  if (f.file === undefined) return "";
  return `${f.line === undefined ? f.file : `${f.file}:${f.line}:${f.column}`}: `;
};

/** Prints the findings as text (or JSON) under `title` and returns the exit code: errors fail, warnings don't. */
export function report(findings: readonly Finding[], ports: Ports, title: string, json = false): number {
  const errors = findings.filter((f) => f.level === "error").length;
  const warnings = findings.length - errors;
  if (json) ports.out(JSON.stringify({ ok: errors === 0, errors, warnings, findings }, null, 2));
  else {
    for (const f of findings) ports.out(`${where(f)}${f.level}: ${f.message}`);
    ports.out(`${title}: ${findings.length === 0 ? "no problems found" : `${count(errors, "error")}, ${count(warnings, "warning")}`}`);
  }
  return errors === 0 ? EXIT.ok : EXIT.failure;
}

export function validateCommand(ports: Ports): Command {
  return {
    name: "validate",
    summary: "check the manifest, bundle, accessibility and permission usage",
    flags: { "--json": "print the report as JSON, for CI" },
    run: async ({ project, flags }) => report(validate(project, ports), ports, "notcho validate", flags.has("--json")),
  };
}
