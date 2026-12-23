import type { HostErrorName } from "./protocol.ts";

// The errors host APIs throw (§11.3, §11.5). The bridge names each error as the core does; `fromHost` gives it its class.

/** The manifest doesn't declare the permission the API needs; thrown at once. */
export class PermissionNotDeclaredError extends Error {
  override name = "PermissionNotDeclaredError";
}

/** The user denied the permission the API needs. */
export class PermissionDeniedError extends Error {
  override name = "PermissionDeniedError";
}

/** A gesture-gated API was called outside a handler's 1 s gesture window (§10.3). */
export class GestureRequiredError extends Error {
  override name = "GestureRequiredError";
}

/** The manifest's network allowlist doesn't include the host (§13.3). */
export class NetworkBlockedError extends Error {
  override name = "NetworkBlockedError";
}

/** The plugin's storage would go over its quota (§11.5). */
export class StorageQuotaError extends Error {
  override name = "StorageQuotaError";
}

// Keyed by name, not by class name, which a minifier may change.
const byName: Record<HostErrorName, new (message: string) => Error> = {
  PermissionNotDeclaredError,
  PermissionDeniedError,
  GestureRequiredError,
  NetworkBlockedError,
  StorageQuotaError,
  TypeError,
};

/** `error` as an instance of the SDK's class for its name; anything else unchanged. */
export function fromHost(error: unknown): unknown {
  if (!(error instanceof Error) || !Object.hasOwn(byName, error.name)) return error;
  return new byName[error.name as HostErrorName](error.message);
}
