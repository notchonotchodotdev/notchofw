import { join } from "node:path";
import type { Ports } from "./ports.ts";

/** The package holding the prebuilt native `notcho` for each `<platform>-<arch>` (spec §18). */
export const PLATFORM_PACKAGES: Readonly<Record<string, string>> = {
  "darwin-arm64": "@notcho/cli-darwin-arm64",
  "darwin-x64": "@notcho/cli-darwin-x64",
  "win32-x64": "@notcho/cli-win32-x64",
  "linux-x64": "@notcho/cli-linux-x64",
  "linux-arm64": "@notcho/cli-linux-arm64",
};

const REINSTALL = "reinstall @notcho/cli with its optional dependencies (not --omit=optional or --no-optional)";

/** Where this platform's native `notcho` is, or why it can't be run. */
export function nativeBinary(ports: Ports): { path: string } | { error: string } {
  const name = PLATFORM_PACKAGES[`${ports.platform}-${ports.arch}`];
  if (name === undefined) {
    return {
      error: `notcho has no prebuilt binary for ${ports.platform} ${ports.arch}: it runs on macOS arm64/x64, Windows x64 and Linux x64/arm64`,
    };
  }
  const folder = ports.resolvePackage(name);
  if (folder === undefined) return { error: `${name} isn't installed: ${REINSTALL}` };
  const path = join(folder, "bin", ports.platform === "win32" ? "notcho.exe" : "notcho");
  return ports.exists(path) ? { path } : { error: `${path} is missing: ${REINSTALL}` };
}
