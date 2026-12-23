import semver from "semver";
import schema from "../../../crates/notcho-protocol/generated/schema/manifest.schema.json" with { type: "json" };
import type { Finding } from "./findings.ts";
import { MANIFEST } from "./project.ts";
import type { Permission } from "./protocol.ts";

// The rules of spec §12.2, mirroring notcho-protocol's `Manifest::parse` (the host's check), but
// reporting every problem instead of the first. Field names and enums come from the generated schema.
// shortcut: the rules themselves are a second copy of the Rust ones; route this through the `notcho`
// binary once it ships (T-1209), or share a conformance corpus.

const SCHEMA_VERSION = 1;
const MAX_ID_CHARS = 128;
const MAX_NAME_CHARS = 40;
const RESERVED_ID_PREFIXES = ["dev.notchonotcho.", "com.apple."];
const PERMISSIONS = schema.$defs.Permission.enum as Permission[];
// semver.org's own pattern; `semver.valid` would accept a leading `v` or `=` and drop build metadata.
const SEMVER =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*)(?:\.(?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*))*))?(?:\+([0-9a-zA-Z-]+(?:\.[0-9a-zA-Z-]+)*))?$/;
const NESTED_FIELDS: Record<string, readonly string[]> = { engines: ["notcho"], network: ["hosts"] };

export interface ManifestCheck {
  findings: Finding[];
  /** The declared permissions that are valid, or undefined when the manifest can't be read that far. */
  permissions: Permission[] | undefined;
}

type Json = Record<string, unknown>;
const isObject = (value: unknown): value is Json => typeof value === "object" && value !== null && !Array.isArray(value);

/** Checks the text of `notcho.json`. */
export function checkManifest(text: string): ManifestCheck {
  const findings: Finding[] = [];
  const error = (field: string, message: string) => void findings.push({ level: "error", file: MANIFEST, message: `${field}: ${message}` });
  const warn = (message: string) => void findings.push({ level: "warning", file: MANIFEST, message });
  const refuse = (message: string): ManifestCheck => ({ findings: [{ level: "error", file: MANIFEST, message }], permissions: undefined });

  let manifest: unknown;
  try {
    manifest = JSON.parse(text);
  } catch (e) {
    return refuse(`not valid JSON: ${(e as Error).message}`);
  }
  if (!isObject(manifest)) return refuse("the manifest must be a JSON object");
  const schemaVersion = manifest.schemaVersion;
  if (schemaVersion === undefined) return refuse("schemaVersion: schemaVersion is required");
  if (schemaVersion !== SCHEMA_VERSION) {
    return refuse(
      `schemaVersion: schemaVersion ${JSON.stringify(schemaVersion)} is not supported; this version of Notcho reads schema version ${SCHEMA_VERSION}`,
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
  const oneOf = (field: string, allowed: readonly string[]) => {
    const value = required(field);
    if (value !== undefined && !allowed.includes(value)) error(field, `\`${value}\` is not one of ${allowed.join(", ")}`);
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
  if (name !== undefined && (name.trim() === "" || [...name].length > MAX_NAME_CHARS)) error("name", "a name is 1 to 40 characters");
  const version = required("version");
  if (version !== undefined && !SEMVER.test(version)) error("version", `\`${version}\` is not a semver version such as 1.0.0`);
  optional("description");
  optional("author");
  const category = oneOf("category", schema.$defs.Category.enum);
  oneOf("presentation", schema.$defs.Presentation.enum);

  if (manifest.engines === undefined) error("engines", "engines is required");
  const engines = nested("engines", "a `notcho` range");
  const range = engines && stringField("engines.notcho", engines.notcho, true);
  if (range !== undefined && semver.validRange(range) === null)
    error("engines.notcho", `\`${range}\` is not a semver range such as ^1.0.0`);

  const permissions = checkPermissions(manifest.permissions, error);
  if (category === "alert" && permissions && !permissions.includes("notch.alert")) {
    error("category", "category `alert` needs the `notch.alert` permission");
  }

  const network = nested("network", "a `hosts` list");
  const hosts = network?.hosts;
  const networkMalformed = manifest.network !== undefined && manifest.network !== null && network === undefined;
  if (permissions?.includes("network") && !networkMalformed) {
    if (hosts === undefined || hosts === null) error("network.hosts", "network.hosts is required with the `network` permission");
    else if (!Array.isArray(hosts)) error("network.hosts", "must be a list of hostnames");
    else if (hosts.length === 0) error("network.hosts", "list at least one host");
    else {
      for (const host of hosts) {
        const problem = typeof host === "string" ? hostProblem(host) : "must be a string";
        if (problem) error("network.hosts", `\`${String(host)}\`: ${problem}`);
      }
    }
  } else if (Array.isArray(hosts) && hosts.length > 0) warn("network.hosts is ignored without the `network` permission");

  return { findings, permissions };
}

/** The valid declared permissions, after reporting the invalid and repeated ones; undefined if not a list. */
function checkPermissions(value: unknown, error: (field: string, message: string) => void): Permission[] | undefined {
  if (value === undefined) return [];
  if (!Array.isArray(value)) {
    error("permissions", "must be a list of permissions");
    return undefined;
  }
  const permissions: Permission[] = [];
  for (const p of value) {
    if (!PERMISSIONS.includes(p)) error("permissions", `\`${String(p)}\` is not one of ${PERMISSIONS.join(", ")}`);
    else if (permissions.includes(p)) error("permissions", `\`${p}\` is listed twice`);
    else permissions.push(p);
  }
  return permissions;
}

function idProblem(id: string): string | undefined {
  if (!/^[a-z0-9.-]*$/.test(id)) return "use lowercase letters, digits, `-` and `.` only";
  if (id.length > MAX_ID_CHARS) return "an id is at most 128 characters";
  const segments = id.split(".");
  if (segments.includes("")) return "an id has no empty segment (no leading, trailing or double dot)";
  if (segments.length < 3) return "an id is reverse-DNS with at least 3 segments, e.g. com.example.focus";
  if (RESERVED_ID_PREFIXES.some((p) => id.startsWith(p))) return "ids starting with `dev.notchonotcho.` or `com.apple.` are reserved";
  return undefined;
}

/** A `network.hosts` entry: a lowercase hostname, optionally starting with `*.`. */
function hostProblem(host: string): string | undefined {
  if (host === "") return "a host must not be empty";
  if (host.includes("://")) return "no scheme: write the hostname only";
  if (host.includes("/")) return "no path: write the hostname only";
  if (host.startsWith("[")) return "IP addresses are not allowed";
  if (host.includes(":")) return "no port: write the hostname only";
  if (!/^[\x20-\x7e]*$/.test(host)) return "write internationalised names in punycode (xn--…)";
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
