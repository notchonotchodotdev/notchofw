import type { Finding } from "./findings.ts";
import { MANIFEST } from "./project.ts";
import type { HostApiPermissions, Permission } from "./protocol.ts";

/** Typed as the generated table, so the compiler keeps it equal to notcho-protocol's (§11.3). */
const HOST_API_PERMISSIONS: HostApiPermissions = {
  "notch.setActive": null,
  "notch.expand": "notch.alert",
  "notch.collapse": null,
  "notch.setExpandedSize": null,
  "notch.setCompactSize": null,
  "notch.setAppearance": null,
  "storage.set": "storage",
  "storage.delete": "storage",
  fetch: "network",
  "fetch.abort": "network",
  "clipboard.readText": "clipboard.read",
  "clipboard.writeText": "clipboard.write",
  openUrl: "openUrl",
};

/** A use of an API that needs a permission, at its place in the sources. */
export interface Use {
  /** The SDK's name for it, e.g. `notch.expand`, whatever the import was called. */
  api: string;
  permission: Permission;
  file: string;
  line: number;
  column: number;
}

/**
 * The API a member path of the SDK (or the global `fetch`) reaches and the permission it needs, if any.
 * Storage reads come from the load's snapshot, not host calls, but still need `storage` (§11.5).
 */
export function permissionFor(path: readonly string[]): { api: string; permission: Permission } | undefined {
  const [first, second] = path;
  for (const api of [`${first}.${second}`, `${first}`]) {
    const permission = HOST_API_PERMISSIONS[api as keyof HostApiPermissions];
    if (permission !== undefined) return permission === null ? undefined : { api, permission };
  }
  if (first === "storage") return { api: path.slice(0, 2).join("."), permission: "storage" };
  if (first === "persistedStore") return { api: first, permission: "storage" };
  return undefined;
}

/**
 * An API used without its permission is an error; a declared permission never used is a warning (§18). `bundled` are
 * the permissions the bundle's code uses beyond what the sources show (an npm package's `fetch`): never warned unused.
 */
export function checkPermissionUsage(
  uses: readonly Use[],
  declared: readonly Permission[],
  bundled: readonly Permission[] = [],
): Finding[] {
  const findings: Finding[] = [];
  for (const { api, permission, file, line, column } of uses) {
    if (!declared.includes(permission)) {
      findings.push({
        level: "error",
        file,
        line,
        column,
        message: `\`${api}\` needs the \`${permission}\` permission: add \`${permission}\` to permissions in ${MANIFEST}`,
      });
    }
  }
  for (const permission of declared) {
    if (!uses.some((u) => u.permission === permission) && !bundled.includes(permission)) {
      findings.push({ level: "warning", file: MANIFEST, message: `the \`${permission}\` permission is declared but never used` });
    }
  }
  return findings;
}
