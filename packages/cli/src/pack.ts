import { join } from "node:path";
import { isDeepStrictEqual } from "node:util";
import type { Target } from "@notcho/test/environment";
import { deflateSync, strFromU8, unzipSync, zipSync } from "fflate";
import { build, TARGET_FLAGS, targetOf } from "./build.ts";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import type { Finding } from "./findings.ts";
import { LOCALES, localeOf } from "./locales.ts";
import { RUST_SPACE } from "./manifest.ts";
import { nativeNotcho } from "./native.ts";
import type { EntryKind, Ports } from "./ports.ts";
import { inProject, MANIFEST, OUT_DIR, PACKAGED_MANIFEST } from "./project.ts";
import { WINDOWS_DEVICE_NAMES } from "./protocol.ts";
import { report } from "./validate.ts";

// The archive rules of spec §12.1, as notcho-core's `read_package` checks them on install, so that
// what `notcho pack` writes installs. Names outside the allowed set are left out with a warning;
// anything else the core would refuse stops the pack, with a message for the file to fix. When a
// signing key exists, the native notcho signs the package (`sign-package`, ADR 0031). Then the
// core's own reader checks what was written, through the native notcho (`verify-package`).

const TITLE = "notcho pack";
const SIGNATURE = "notcho.sig";
const SIGN = "--sign";
/** `sign-package`'s exit code when there is no key to sign with. */
const NO_KEY = 3;
/** `sign-package`'s exit code when the keychain couldn't be reached, so a key in it couldn't sign. */
const NO_KEYCHAIN = 4;
const MB = 1024 * 1024;
const MAX_COMPRESSED = 20 * MB;
const MAX_UNCOMPRESSED = 50 * MB;
const MAX_ENTRIES = 500;
const MAX_RATIO = 100;
export const ASSETS = "assets";
/** What goes into the package from `dist/`, under the name it has there. */
const FROM_DIST = [MANIFEST, "index.js", "index.js.map"];
const IMAGE = /\.(png|jpe?g|gif|webp)$/i;
const UNPORTABLE = /[\\:\p{Cc}]/u;
const TRAILING_SPACE = new RegExp(`${RUST_SPACE}+$`);
/** A DOS time stamp of 1980-01-01 00:00 in any time zone: fflate reads the date's local fields. */
const MTIME = new Date(1980, 0, 1);
/** How each archive format the core refuses to nest starts, at `offset`. */
const ARCHIVE_SIGNATURES: readonly (readonly [number, readonly number[]])[] = [
  [0, [0x50, 0x4b, 0x03, 0x04]], // zip
  [0, [0x50, 0x4b, 0x05, 0x06]], // empty zip
  [0, [0x1f, 0x8b]], // gzip
  [0, [0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c]], // 7-Zip
  [0, [0x52, 0x61, 0x72, 0x21, 0x1a, 0x07]], // RAR
  [0, [0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00]], // xz
  [0, [0x28, 0xb5, 0x2f, 0xfd]], // zstd
  [4, [0x31, 0x41, 0x59, 0x26, 0x53, 0x59]], // bzip2, after `BZh` and the block size
  [257, [0x75, 0x73, 0x74, 0x61, 0x72, 0x00]], // POSIX tar
  [257, [0x75, 0x73, 0x74, 0x61, 0x72, 0x20, 0x20, 0x00]], // GNU tar
];

/** `notcho pack`: build, then write the `.notchoplugin` (§12.1, §18). */
export function packCommand(ports: Ports): Command {
  return {
    name: "pack",
    summary: "build, then put dist/, assets/ and locales/ into <id>-<version>.notchoplugin",
    flags: { ...TARGET_FLAGS, [SIGN]: "fail unless the package is signed (it is signed whenever a key exists: notcho keys)" },
    run: (invocation) => pack(invocation.project, ports, targetOf(invocation), invocation.flags.has(SIGN)),
  };
}

/** Why an entry under `assets/` is left out of the package, or undefined if it goes in. */
export function exclusionReason(name: string, kind: EntryKind): string | undefined {
  if (kind === "symlink") return "a symlink";
  if (kind === "other") return "not a file or folder";
  if (["", ".", ".."].includes(name)) return "a package path has no empty, `.` or `..` segment";
  if (UNPORTABLE.test(name)) return "a package path can't hold `\\`, `:` or control characters";
  if (isWindowsReserved(name)) return "a reserved file name on Windows";
  if (kind === "file" && !IMAGE.test(name)) return "assets/ holds PNG, JPEG, GIF and WebP images only";
  return undefined;
}

/** Why `notcho pack` would leave out the project-relative `path` an Image shows, or undefined if it goes in. */
export function assetProblem(path: string): string | undefined {
  const [top, ...rest] = path.split("/");
  if (top !== ASSETS || rest.length === 0) return `an Image shows files under ${ASSETS}/ only`;
  return rest.map((name, i) => exclusionReason(name, i === rest.length - 1 ? "file" : "directory")).find((reason) => reason);
}

/** Whether Windows refuses `name`, as the core's `is_windows_reserved` judges it: a device name whatever its
 * extension, case or trailing space (`con.png`, `COM1`, `con .png`), or a name ending in `.` or a space. */
export function isWindowsReserved(name: string): boolean {
  const stem = (name.split(".")[0] as string).replace(TRAILING_SPACE, "").toLowerCase();
  return /[. ]$/.test(name) || WINDOWS_DEVICE_NAMES.includes(stem);
}

/** Runs `notcho pack` in `project` and returns its exit code; `mustSign` fails it unless it is signed. */
export async function pack(project: string, ports: Ports, target: Target, mustSign = false): Promise<number> {
  const built = await build(project, ports, { target });
  if (built !== EXIT.ok) return built;
  // A successful build wrote a valid manifest, so the id and version are safe in a file name.
  const { id, version } = JSON.parse(ports.readText(inProject(project, PACKAGED_MANIFEST)) as string) as Record<string, string>;
  const output = `${id}-${version}.notchoplugin`;

  const findings: Finding[] = [];
  const warn = (file: string, reason: string) => void findings.push({ level: "warning", file, message: `not packed: ${reason}` });
  const files = new Map<string, Uint8Array>();
  for (const name of FROM_DIST) {
    const data = ports.readBytes(inProject(project, `${OUT_DIR}/${name}`));
    if (data) files.set(name, data);
  }
  for (const { name, kind } of sorted(ports.list(inProject(project, OUT_DIR)))) {
    // The app notcho build --app writes there is no package's.
    if (kind === "directory" && name.endsWith(".app")) continue;
    if (!FROM_DIST.includes(name)) warn(`${OUT_DIR}/${name}`, "a package holds only notcho.json, index.js and index.js.map from dist/");
  }
  for (const [path, data] of readAssets(project, ports, warn)) files.set(path, data);

  const errors = packageProblems(files, output);
  if (errors.length > 0) return report([...findings, ...errors], ports, TITLE);
  let archive = zip(files);
  if (archive.length > MAX_COMPRESSED) {
    return report([...findings, { level: "error", file: output, message: "the package would be over 20 MB" }], ports, TITLE);
  }

  // Signed and checked under a temporary name first, so a refusal leaves the package that was there before.
  const temp = ports.makeTempDir("notcho-pack-");
  const checking = join(temp, output);
  ports.writeBytes(checking, archive);
  const native = nativeNotcho(ports);
  const signed = await signWithCore(native, checking, output, project, ports, mustSign);
  if ("signature" in signed) {
    files.set(SIGNATURE, signed.signature);
    archive = zip(files);
    ports.writeBytes(checking, archive);
  }
  if ("warning" in signed) findings.push(signed.warning);
  const checked = "error" in signed ? { finding: signed.error } : await checkWithCore(native, checking, output, project, ports);
  ports.remove(temp);
  if (checked.finding?.level === "error") return report([...findings, checked.finding], ports, TITLE);
  if (checked.finding) findings.push(checked.finding);
  const path = inProject(project, output);
  const replacing = ports.exists(path);
  const kept = "signature" in signed && countersigned(ports.readBytes(path), signed.signature);
  if (!kept) ports.writeBytes(path, archive);
  report(findings, ports, TITLE);
  ports.out(
    `${TITLE}: ${kept ? `kept the countersigned ${output}: its files are unchanged` : `${replacing ? "replaced" : "wrote"} ${output} (${files.size} files)`}`,
  );
  if ("signature" in signed) ports.out(`${TITLE}: ${checked.verdict}`);
  return EXIT.ok;
}

/**
 * Whether `existing` is this package as the marketplace countersigned it (ADR 0032 §4): its `notcho.sig` is `signature`
 * with a countersignature added. An app build must bundle those very bytes, so packing again keeps them.
 */
function countersigned(existing: Uint8Array | undefined, signature: Uint8Array): boolean {
  try {
    const sig = unzipSync(existing as Uint8Array, { filter: (file) => file.name === SIGNATURE })[SIGNATURE] as Uint8Array;
    const { countersignature, ...rest } = JSON.parse(strFromU8(sig));
    return countersignature !== undefined && isDeepStrictEqual(rest, JSON.parse(strFromU8(signature)));
  } catch {
    // Not a package, or no signature that reads.
    return false;
  }
}

/** The package's bytes, deflated except what would pass the core's 100:1 limit, with a fixed time stamp. */
const zip = (files: Map<string, Uint8Array>) =>
  zipSync(Object.fromEntries([...files].map(([name, data]) => [name, [data, { level: deflatesTooWell(data) ? 0 : 9, mtime: MTIME }]])));

type Native = ReturnType<typeof nativeNotcho>;

/**
 * Has the native notcho sign the package at `path` with the developer's key: its `notcho.sig`; nothing when there is no
 * key (or no native notcho to ask) and `mustSign` is off; a warning when the keychain a key may be in couldn't be
 * reached and `mustSign` is off; else why it couldn't.
 */
async function signWithCore(
  native: Native,
  path: string,
  output: string,
  project: string,
  ports: Ports,
  mustSign: boolean,
): Promise<{ signature: Uint8Array } | { error: Finding } | { warning: Finding } | Record<string, never>> {
  const error = (message: string): { error: Finding } => ({ error: { level: "error", file: output, message: `not signed: ${message}` } });
  if ("error" in native) return mustSign ? error(native.error) : {};
  const { code, stdout, stderr } = await ports.run(native.path, ["sign-package", path], project);
  if (code === NO_KEY && !mustSign) return {};
  const reason = stderr.trim().replace(/^notcho: /, "");
  if (code === NO_KEYCHAIN && !mustSign) return { warning: { level: "warning", file: output, message: `not signed: ${reason}` } };
  if (code !== 0) return error(reason);
  return { signature: new TextEncoder().encode(stdout) };
}

/**
 * The core's verdict on the package at `path`: an error when it refuses it, a warning when no native notcho is there to
 * ask; and what it says of the signature (`signed by …` or `unsigned`).
 */
async function checkWithCore(
  native: Native,
  path: string,
  output: string,
  project: string,
  ports: Ports,
): Promise<{ finding?: Finding; verdict?: string }> {
  if ("error" in native) {
    return { finding: { level: "warning", file: output, message: `not checked with the core's own reader: ${native.error}` } };
  }
  const { code, stdout, stderr } = await ports.run(native.path, ["verify-package", path], project);
  if (code === 0) return { verdict: stdout.trim() };
  return { finding: { level: "error", file: output, message: `the core refuses the package: ${stderr.trim().replace(/^notcho: /, "")}` } };
}

const sorted = (entries: { name: string; kind: EntryKind }[]) => entries.sort((a, b) => (a.name < b.name ? -1 : 1));

/**
 * The images under the project's assets/ and the message catalogs in its locales/ that go into its package, by path;
 * `warn` hears of each one left out.
 */
export function readAssets(project: string, ports: Ports, warn: (file: string, reason: string) => void): Map<string, Uint8Array> {
  const files = new Map<string, Uint8Array>();
  // Listing a symlinked folder would follow it out of the project.
  const linked = (folder: string) => ports.list(project).some(({ name, kind }) => name === folder && kind === "symlink");
  if (linked(ASSETS)) warn(ASSETS, "a symlink");
  else addAssets(project, ASSETS, ports, files, warn);
  if (linked(LOCALES)) warn(LOCALES, "a symlink");
  else
    for (const { name, kind } of sorted(ports.list(inProject(project, LOCALES)))) {
      const path = `${LOCALES}/${name}`;
      if (kind === "file" && localeOf(name) !== undefined) files.set(path, ports.readBytes(inProject(project, path)) as Uint8Array);
      else warn(path, `${LOCALES}/ holds message catalogs only, each named by its language, such as en.json or pt-BR.json`);
    }
  return files;
}

/** Adds the images under `dir` (project-relative), depth first in name order, reporting what it leaves out. */
function addAssets(
  project: string,
  dir: string,
  ports: Ports,
  files: Map<string, Uint8Array>,
  warn: (file: string, reason: string) => void,
) {
  for (const { name, kind } of sorted(ports.list(inProject(project, dir)))) {
    const path = `${dir}/${name}`;
    const reason = exclusionReason(name, kind);
    if (reason) warn(path, reason);
    else if (kind === "directory") addAssets(project, path, ports, files, warn);
    else files.set(path, ports.readBytes(inProject(project, path)) as Uint8Array);
  }
}

/** What would make the core refuse the package: clashing names, too many files or bytes, nested archives. */
function packageProblems(files: Map<string, Uint8Array>, output: string): Finding[] {
  const problems: Finding[] = [];
  const error = (file: string, message: string) => void problems.push({ level: "error", file, message });
  const seen = new Map<string, string>();
  for (const name of files.keys()) {
    const folded = name.toLowerCase().normalize("NFC");
    const first = seen.get(folded);
    if (first === undefined) seen.set(folded, name);
    else error(name, `${first} is the same name once case and Unicode normalisation are ignored: rename one`);
  }
  if (files.size > MAX_ENTRIES) error(output, `the package would hold ${files.size} files; at most ${MAX_ENTRIES} are allowed`);
  const total = [...files.values()].reduce((sum, data) => sum + data.length, 0);
  if (total > MAX_UNCOMPRESSED) error(output, "the package would unpack to over 50 MB");
  for (const [name, data] of files) if (isArchive(data)) error(name, "an archive: a package can't hold one");
  return problems;
}

/** Whether deflating `data` would pass the core's 100:1 zip-bomb limit; such data is stored instead. */
const deflatesTooWell = (data: Uint8Array) => data.length > deflateSync(data, { level: 9 }).length * MAX_RATIO;

const isArchive = (data: Uint8Array) =>
  ARCHIVE_SIGNATURES.some(([offset, signature]) => signature.every((byte, i) => data[offset + i] === byte));
