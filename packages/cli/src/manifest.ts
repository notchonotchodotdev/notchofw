import semver from "semver";
import type { Finding } from "./findings.ts";
import schema from "./generated/manifest.schema.json" with { type: "json" };
import { MANIFEST } from "./project.ts";
import { type Permission, WINDOWS_DEVICE_NAMES } from "./protocol.ts";
import { closest } from "./suggest.ts";

// The rules of spec §12.2, mirroring notcho-protocol's `Manifest::parse` (the host's check), but
// reporting every problem instead of the first. Field names and enums come from the generated schema;
// the rules are a second copy of the Rust ones, kept in step by the conformance corpus both test
// suites read (crates/notcho-protocol/tests/fixtures/manifest-corpus.json).

const SCHEMA_VERSION = 1;
const MAX_ID_CHARS = 128;
const MAX_NAME_CHARS = 40;
const RESERVED_ID_PREFIXES = ["dev.notchonotcho.", "com.apple."];
const MAX_BUNDLE_ID_CHARS = 155;
/** The first notcho that checks a paid plugin's license (ADR 0033 §4). */
const LICENSE_HOST = "1.0.0";
/** The oldest macOS notcho runs on (spec §15.7). */
const MINIMUM_MACOS = 14;
const APP_CATEGORIES = schema.$defs.AppCategory.enum;
const PERMISSIONS = schema.$defs.Permission.enum as Permission[];
// semver.org's pattern, as the host's nodejs-semver reads it: no leading zeros in numeric build
// identifiers either, at most 256 characters, numbers no larger than JavaScript's safe integers.
// `semver.valid` would accept a leading `v` or `=` and drop build metadata.
const IDENTIFIER = "(?:0|[1-9]\\d*|\\d*[a-zA-Z-][0-9a-zA-Z-]*)";
const NUMBER = "(0|[1-9]\\d*)";
const SEMVER = new RegExp(
  `^${NUMBER}\\.${NUMBER}\\.${NUMBER}(?:-${IDENTIFIER}(?:\\.${IDENTIFIER})*)?(?:\\+${IDENTIFIER}(?:\\.${IDENTIFIER})*)?$`,
);
const MAX_VERSION_CHARS = 256;
const MAX_ABI = 0xffff_ffff;
const NESTED_FIELDS: Record<string, readonly string[]> = {
  engines: ["notcho"],
  network: ["hosts"],
  build: ["sdk", "abi"],
  license: ["marketplace"],
  app: Object.keys(schema.$defs.App.properties),
};
/** What Rust's `str::trim` removes (Unicode White_Space); JavaScript's `trim` also removes U+FEFF and keeps U+0085. */
export const RUST_SPACE = "[\\t\\n\\v\\f\\r \\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000]";
const RUST_WHITESPACE = new RegExp(`^${RUST_SPACE}*$`);
/** The integer fields; the host refuses them written as a fraction or exponent, even `1.0`. */
const INTEGER_FIELDS = ["schemaVersion", "abi"];

export interface ManifestCheck {
  findings: Finding[];
  /** The declared permissions that are valid, or undefined when the manifest can't be read that far. */
  permissions: Permission[] | undefined;
  /** The standalone app's icon, when the manifest names a valid path; `notcho validate` checks the file. */
  icon?: string | undefined;
}

/** A BCP 47 language tag's shape, as the host's `is_language_tag` reads it: a 2–3 letter language, then subtags. */
export const LANGUAGE_TAG = /^[A-Za-z]{2,3}(-[A-Za-z0-9]{1,8})*$/;
/** What is wrong with a name, as the core's `check_name` judges it, or undefined. */
function nameProblem(name: string): string | undefined {
  if (RUST_WHITESPACE.test(name) || [...name].length > MAX_NAME_CHARS) return "a name is 1 to 40 characters";
  if (/\p{Cc}/u.test(name)) return "a name holds no control characters";
  return undefined;
}

type Json = Record<string, unknown>;
const isObject = (value: unknown): value is Json => typeof value === "object" && value !== null && !Array.isArray(value);

/** Checks the text of `notcho.json`. */
export function checkManifest(text: string): ManifestCheck {
  const findings: Finding[] = [];
  // A message that starts with its field (`name is required`) needs no `field:` before it.
  const error = (field: string, message: string) =>
    void findings.push({ level: "error", file: MANIFEST, message: message.startsWith(`${field} `) ? message : `${field}: ${message}` });
  const warn = (message: string) => void findings.push({ level: "warning", file: MANIFEST, message });
  const refuse = (message: string): ManifestCheck => ({ findings: [{ level: "error", file: MANIFEST, message }], permissions: undefined });

  let manifest: unknown;
  try {
    manifest = JSON.parse(text, keepWrittenFloats);
  } catch (e) {
    const where = jsonErrorAt(text) as { line: number; column: number };
    return {
      findings: [{ level: "error", file: MANIFEST, ...where, message: `not valid JSON: ${(e as Error).message}` }],
      permissions: undefined,
    };
  }
  if (!isObject(manifest)) return refuse("the manifest must be a JSON object");
  const schemaVersion = manifest.schemaVersion;
  if (schemaVersion === undefined) return refuse("schemaVersion is required");
  if (schemaVersion !== SCHEMA_VERSION) {
    return refuse(
      `schemaVersion ${JSON.stringify(schemaVersion)} is not supported; this version of notcho reads schema version ${SCHEMA_VERSION}`,
    );
  }

  for (const field of Object.keys(manifest)) if (!(field in schema.properties)) warn(`unknown field \`${field}\` ignored`);

  /** The field as a string, or undefined after reporting why it isn't one. */
  const stringField = (field: string, value: unknown, required: boolean): string | undefined => {
    if (typeof value === "string") return value;
    if (value === undefined || value === null) {
      if (required) error(field, `${field} is required`);
    } else error(field, "must be a string");
    return undefined;
  };
  const required = (field: string) => stringField(field, manifest[field], true);
  const optional = (field: string) => void stringField(field, manifest[field], false);
  const engines = isObject(manifest.engines) ? manifest.engines.notcho : undefined;
  const range = typeof engines === "string" ? ` (engines.notcho is \`${engines}\`)` : "";
  /** A value this version lacks: a typo of a known one, else one a newer notcho may know (§21). */
  const unknown = (value: string, allowed: readonly string[]) => {
    const hint = closest(value, allowed);
    const why = hint === undefined ? `; it may need a newer notcho${range}` : `: did you mean \`${hint}\`?`;
    return `\`${value}\` is not one of ${allowed.join(", ")}${why}`;
  };
  const oneOf = (field: string, allowed: readonly string[]) => {
    const value = required(field);
    if (value !== undefined && !allowed.includes(value)) error(field, unknown(value, allowed));
    return value;
  };
  /** The nested object, after warning about its unknown fields; undefined if absent or not an object. */
  const nested = (field: string, shape: string): Json | undefined => {
    const value = manifest[field];
    if (value === undefined || value === null) return undefined;
    if (!isObject(value)) {
      error(field, `must be an object with ${shape}`);
      return undefined;
    }
    for (const key of Object.keys(value))
      if (!(NESTED_FIELDS[field] as readonly string[]).includes(key)) warn(`unknown field \`${field}.${key}\` ignored`);
    return value;
  };

  optional("$schema");
  const id = required("id");
  if (id !== undefined) {
    const problem = idProblem(id);
    if (problem) error("id", problem);
  }
  const name = required("name");
  const nameIssue = name === undefined ? undefined : nameProblem(name);
  if (nameIssue) error("name", nameIssue);
  const version = required("version");
  if (version !== undefined && !isSemver(version)) error("version", `\`${version}\` is not a semver version such as 1.0.0`);
  optional("description");
  optional("author");
  const tagProblem = (tag: string) => `\`${tag}\` is not a BCP 47 language tag such as en or pt-BR`;
  const defaultLocale = stringField("defaultLocale", manifest.defaultLocale, false);
  if (defaultLocale !== undefined && !LANGUAGE_TAG.test(defaultLocale)) error("defaultLocale", tagProblem(defaultLocale));
  const localized = manifest.localized ?? undefined;
  if (localized !== undefined && !isObject(localized)) error("localized", "must be an object of names and descriptions by language");
  for (const [tag, entry] of Object.entries(isObject(localized) ? localized : {})) {
    const field = `localized.${tag}`;
    if (!LANGUAGE_TAG.test(tag)) error("localized", tagProblem(tag));
    if (!isObject(entry)) {
      error(field, "must be an object with `name` and `description`");
      continue;
    }
    for (const key of Object.keys(entry)) if (key !== "name" && key !== "description") warn(`unknown field \`${field}.${key}\` ignored`);
    const localizedName = stringField(`${field}.name`, entry.name, false);
    const localizedIssue = localizedName === undefined ? undefined : nameProblem(localizedName);
    if (localizedIssue) error(`${field}.name`, localizedIssue);
    stringField(`${field}.description`, entry.description, false);
  }
  const category = oneOf("category", schema.$defs.Category.enum);
  oneOf("presentation", schema.$defs.Presentation.enum);
  const keepPage = manifest.keepPageOnUpdate;
  if (keepPage != null && typeof keepPage !== "boolean") error("keepPageOnUpdate", "must be true or false");
  const feed = stringField("updates", manifest.updates, false);
  if (feed !== undefined && !isHttpsUrl(feed)) error("updates", `\`${feed}\` is not an https URL, such as https://example.com/feed.json`);
  const licenseSection = nested("license", "a `marketplace` name");
  const marketplace = licenseSection && stringField("license.marketplace", licenseSection.marketplace, true);
  if (marketplace !== undefined && RUST_WHITESPACE.test(marketplace))
    error("license.marketplace", "must name a marketplace, such as market.notchonotcho.dev");

  if (manifest.engines === undefined || manifest.engines === null) error("engines", "engines is required");
  const enginesSection = nested("engines", "a `notcho` range");
  const enginesRange = enginesSection && stringField("engines.notcho", enginesSection.notcho, true);
  if (enginesRange !== undefined && semver.validRange(enginesRange) === null)
    error("engines.notcho", `\`${enginesRange}\` is not a semver range such as ^1.0.0`);
  // The CLI's alone (ADR 0033 §4): a host older than LICENSE_HOST doesn't know `license`, so it runs the plugin free.
  else if (marketplace !== undefined && enginesRange !== undefined && !semver.subset(enginesRange, `>=${LICENSE_HOST}-0`))
    warn(
      `engines.notcho \`${enginesRange}\` allows notcho older than ${LICENSE_HOST}, which runs a paid plugin without checking its license: require ^${LICENSE_HOST} or later`,
    );

  const permissions = checkPermissions(manifest.permissions, error, unknown);
  if (category === "alert" && permissions && !permissions.includes("notch.alert")) {
    error("category", "category `alert` needs the `notch.alert` permission");
  }

  const network = nested("network", "a `hosts` list");
  const networkMalformed = manifest.network !== undefined && manifest.network !== null && network === undefined;
  const hosts = network?.hosts ?? undefined;
  if (hosts !== undefined && !Array.isArray(hosts)) error("network.hosts", "must be a list of hostnames");
  const hostList: unknown[] = Array.isArray(hosts) ? hosts : [];
  // The host reads the hosts' types whatever the permissions, and checks the names only with `network`.
  for (const host of hostList) if (typeof host !== "string") error("network.hosts", `\`${String(host)}\`: must be a string`);
  if (permissions?.includes("network") && !networkMalformed) {
    if (hosts === undefined) error("network.hosts", "network.hosts is required with the `network` permission");
    else if (Array.isArray(hosts) && hosts.length === 0) error("network.hosts", "list at least one host");
    for (const host of hostList) {
      const problem = typeof host === "string" && hostProblem(host);
      if (problem) error("network.hosts", `\`${host}\`: ${problem}`);
    }
  } else if (hostList.length > 0) warn("network.hosts is ignored without the `network` permission");

  const build = nested("build", "`sdk` and `abi`");
  if (build) {
    stringField("build.sdk", build.sdk, true);
    const abi = build.abi;
    if (abi === undefined || abi === null) error("build.abi", "build.abi is required");
    else if (!Number.isInteger(abi) || (abi as number) < 0 || (abi as number) > MAX_ABI)
      error("build.abi", `must be a whole number from 0 to ${MAX_ABI}`);
  }

  const app = nested("app", "the standalone app's fields");
  const icon = app && checkApp((key) => stringField(`app.${key}`, app[key], false), error, unknown);
  const updates = app?.updates ?? undefined;
  if (updates !== undefined) checkUpdates(updates, stringField, error, warn);

  return { findings, permissions, icon };
}

/** Checks the `app` section (§12.2), each field optional, defaulting from the plugin's; returns its valid icon. */
function checkApp(
  field: (key: string) => string | undefined,
  error: (field: string, message: string) => void,
  unknown: (value: string, allowed: readonly string[]) => string,
): string | undefined {
  const name = field("name");
  const nameIssue = name === undefined ? undefined : nameProblem(name);
  if (nameIssue) error("app.name", nameIssue);
  const bundleId = field("bundleId");
  const problem = bundleId === undefined ? undefined : bundleIdProblem(bundleId);
  if (problem) error("app.bundleId", problem);
  const given = field("icon");
  const icon = given !== undefined && isIconPath(given) ? given : undefined;
  if (given !== undefined && icon === undefined) error("app.icon", "the icon is a PNG under assets/, e.g. assets/icon.png");
  const version = field("version");
  if (version !== undefined && !isNumbers(version, 3, 3)) error("app.version", `\`${version}\` is not three whole numbers such as 1.0.0`);
  field("copyright");
  const category = field("category");
  if (category !== undefined && !APP_CATEGORIES.includes(category)) error("app.category", unknown(category, APP_CATEGORIES));
  const minimum = field("minimumSystemVersion");
  if (minimum === undefined) return icon;
  if (!isNumbers(minimum, 1, 3)) error("app.minimumSystemVersion", `\`${minimum}\` is not a macOS version such as 14.0`);
  else if (Number(minimum.split(".")[0]) < MINIMUM_MACOS)
    error("app.minimumSystemVersion", `\`${minimum}\` is older than macOS ${MINIMUM_MACOS}, the oldest notcho runs on`);
  return icon;
}

const UPDATES_FIELDS = Object.keys(schema.$defs.AppUpdates.properties);
/** 32 bytes in standard base64, as Sparkle's `generate_keys` prints an EdDSA public key: the last character holds 2 bits, the rest 0. */
const PUBLIC_KEY = /^[A-Za-z0-9+/]{42}[AEIMQUYcgkosw048]=$/;
const SPACE_OR_CONTROL = new RegExp(`${RUST_SPACE}|\\p{Cc}`, "u");

/** `https://`, a host, and no space or control character, as the core reads one. */
function isHttpsUrl(url: string): boolean {
  const host = url.startsWith("https://") ? url.slice("https://".length) : "";
  return /^[^/?#:]/.test(host) && !SPACE_OR_CONTROL.test(url);
}

/** Checks `app.updates` (§12.2): the Sparkle feed's https URL and EdDSA public key, both required. */
function checkUpdates(
  updates: unknown,
  stringField: (field: string, value: unknown, required: boolean) => string | undefined,
  error: (field: string, message: string) => void,
  warn: (message: string) => void,
) {
  if (!isObject(updates)) return error("app.updates", "must be an object with `feedUrl` and `publicKey`");
  for (const key of Object.keys(updates)) if (!UPDATES_FIELDS.includes(key)) warn(`unknown field \`app.updates.${key}\` ignored`);
  const feed = stringField("app.updates.feedUrl", updates.feedUrl, true);
  if (feed !== undefined && !isHttpsUrl(feed))
    error("app.updates.feedUrl", `\`${feed}\` is not an https URL, such as https://example.com/appcast.xml`);
  const key = stringField("app.updates.publicKey", updates.publicKey, true);
  if (key !== undefined && !PUBLIC_KEY.test(key))
    error("app.updates.publicKey", `\`${key}\` is not an EdDSA public key: the 44 characters Sparkle's generate_keys prints`);
}

/** Why `id` can't be a bundle id: Apple's characters (letters, digits, `-`), reverse-DNS; case-insensitive. */
function bundleIdProblem(id: string): string | undefined {
  if (!/^[A-Za-z0-9.-]*$/.test(id)) return "use letters, digits, `-` and `.` only";
  if (id.length > MAX_BUNDLE_ID_CHARS) return "a bundle id is at most 155 characters";
  const segments = id.split(".");
  if (segments.includes("")) return "a bundle id has no empty segment (no leading, trailing or double dot)";
  if (segments.length < 2) return "a bundle id is reverse-DNS with at least 2 segments, e.g. com.example.focus";
  const lower = id.toLowerCase();
  if (RESERVED_ID_PREFIXES.some((p) => lower.startsWith(p)))
    return "bundle ids starting with `dev.notchonotcho.` or `com.apple.` are reserved";
  return undefined;
}

/** `assets/…/<name>.png`: no empty, `.` or `..` segment, and no `\\`, `:` or control character. */
function isIconPath(path: string): boolean {
  if (!path.startsWith("assets/")) return false;
  const segments = path.slice("assets/".length).split("/");
  const file = segments.at(-1) as string;
  return (
    file.length > ".png".length &&
    /\.png$/i.test(file) &&
    segments.every((s) => s !== "" && s !== "." && s !== "..") &&
    !/[\\:\p{Cc}]/u.test(path)
  );
}

/** `min` to `max` dot-separated whole numbers without leading zeros, e.g. `14.0`. */
function isNumbers(text: string, min: number, max: number): boolean {
  const parts = text.split(".");
  return parts.length >= min && parts.length <= max && parts.every((p) => /^(?:0|[1-9]\d*)$/.test(p));
}

/** The valid declared permissions, after reporting the invalid and repeated ones; undefined if not a list. */
function checkPermissions(
  value: unknown,
  error: (field: string, message: string) => void,
  unknown: (value: string, allowed: readonly string[]) => string,
): Permission[] | undefined {
  if (value === undefined) return [];
  if (!Array.isArray(value)) {
    error("permissions", "must be a list of permissions");
    return undefined;
  }
  const permissions: Permission[] = [];
  for (const p of value as unknown[]) {
    if (typeof p !== "string") error("permissions", `\`${String(p)}\`: must be a string`);
    else if (!isPermission(p)) error("permissions", unknown(p, PERMISSIONS));
    else if (permissions.includes(p)) error("permissions", `\`${p}\` is listed twice`);
    else permissions.push(p);
  }
  return permissions;
}

const isPermission = (name: string): name is Permission => (PERMISSIONS as string[]).includes(name);

/** JSON.parse's reviver: an integer field written as `1.0` or `1e0` stays as written, so it isn't read as 1. */
const keepWrittenFloats = ((key: string, value: unknown, { source }: { source: string }) =>
  INTEGER_FIELDS.includes(key) && typeof value === "number" && !/^-?\d+$/.test(source)
    ? (JSON as unknown as { rawJSON(text: string): unknown }).rawJSON(source)
    : value) as (key: string, value: unknown) => unknown;

function isSemver(version: string): boolean {
  const match = SEMVER.exec(version);
  return match !== null && version.length <= MAX_VERSION_CHARS && match.slice(1, 4).every((n) => Number(n) <= Number.MAX_SAFE_INTEGER);
}

function idProblem(id: string): string | undefined {
  if (!/^[a-z0-9.-]*$/.test(id)) return "use lowercase letters, digits, `-` and `.` only";
  if (id.length > MAX_ID_CHARS) return "an id is at most 128 characters";
  const segments = id.split(".");
  if (segments.includes("")) return "an id has no empty segment (no leading, trailing or double dot)";
  if (segments.length < 3) return "an id is reverse-DNS with at least 3 segments, e.g. com.example.focus";
  if (RESERVED_ID_PREFIXES.some((p) => id.startsWith(p))) return "ids starting with `dev.notchonotcho.` or `com.apple.` are reserved";
  // The id names the plugin's folder.
  if (WINDOWS_DEVICE_NAMES.includes(segments[0] as string)) return "an id can't start with a Windows device name such as `con` or `com1`";
  return undefined;
}

/** A `network.hosts` entry: a lowercase hostname, optionally starting with `*.`. */
function hostProblem(host: string): string | undefined {
  if (host === "") return "a host must not be empty";
  if (host.includes("://")) return "no scheme: write the hostname only";
  if (host.includes("/")) return "no path: write the hostname only";
  if (host.startsWith("[")) return "IP addresses are not allowed";
  if (host.includes(":")) return "no port: write the hostname only";
  if (/\P{ASCII}/u.test(host)) return "write internationalised names in punycode (xn--…)";
  if (/[A-Z]/.test(host)) return "hostnames are lowercase";
  const name = host.startsWith("*.") ? host.slice(2) : host;
  if (name === "" || host === "*") return "a hostname is needed after `*.`";
  if (name.includes("*")) return "a wildcard is only allowed as a single leading `*.`";
  const labels = name.split(".");
  if (labels.some((l) => !/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(l))) return "each label is 1 to 63 letters, digits or inner `-`";
  if (/^[0-9]+$/.test(labels.at(-1) as string)) return "IP addresses are not allowed";
  if (labels.length < 2) return "a hostname has at least two labels, e.g. example.com";
  return undefined;
}

/**
 * Where `text` stops being JSON, 1-based, or undefined when it is JSON: Bun's JSON.parse doesn't say where.
 * Strings, numbers and literals are matched whole, so a bad one is reported where it starts.
 */
export function jsonErrorAt(text: string): { line: number; column: number } | undefined {
  let at = 0;
  const space = () => {
    while (" \t\n\r".includes(text[at] || "x")) at++;
  };
  const token = (pattern: RegExp) => {
    const match = pattern.exec(text.slice(at));
    if (match === null) throw at;
    at += match[0].length;
  };
  const string = () => token(/^"(?:[ !#-[\]-\u{10ffff}]|\\["\\/bfnrt]|\\u[0-9a-fA-F]{4})*"/u);
  /** The items of a list or object from its opening bracket to `close`, separated by commas. */
  const list = (close: string, item: () => void) => {
    at++;
    space();
    if (text[at] === close) return void at++;
    for (;;) {
      item();
      space();
      if (text[at] === close) return void at++;
      if (text[at] !== ",") throw at;
      at++;
    }
  };
  const member = () => {
    space();
    string();
    space();
    if (text[at] !== ":") throw at;
    at++;
    value();
  };
  const value = (): void => {
    space();
    if (text[at] === "{") list("}", member);
    else if (text[at] === "[") list("]", value);
    else if (text[at] === '"') string();
    else token(/^(?:true|false|null|-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?)/);
  };
  try {
    value();
    space();
    if (at < text.length) throw at;
    return undefined;
  } catch (stop) {
    const before = text.slice(0, stop as number).split("\n");
    return { line: before.length, column: (before.at(-1) as string).length + 1 };
  }
}
