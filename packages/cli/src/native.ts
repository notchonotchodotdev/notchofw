import { basename, dirname, join } from "node:path";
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

/** Where this platform's native `notcho` is, or why it can't be run; `checkout` is the repository root when the CLI runs from a checkout. */
export function nativeBinary(ports: Ports): { path: string } | { error: string; checkout?: string } {
  const name = PLATFORM_PACKAGES[`${ports.platform}-${ports.arch}`];
  if (name === undefined) {
    return {
      error: `notcho has no prebuilt binary for ${ports.platform} ${ports.arch}: it runs on macOS arm64/x64, Windows x64 and Linux x64/arm64`,
    };
  }
  const folder = ports.resolvePackage(name);
  if (folder === undefined) return { error: `${name} isn't installed: ${REINSTALL}` };
  const path = join(folder, "bin", ports.platform === "win32" ? "notcho.exe" : "notcho");
  if (ports.exists(path)) return { path };
  // A checkout links its packaging/npm folders, which hold no binaries: reinstalling can't help there.
  const npm = dirname(folder);
  return basename(npm) === "npm" && basename(dirname(npm)) === "packaging"
    ? { error: `${path} is missing`, checkout: dirname(dirname(npm)) }
    : { error: `${path} is missing: ${REINSTALL}` };
}

/** The native notcho to run: the installed one, or in a checkout the one cargo built there (release, then debug). */
export function nativeNotcho(ports: Ports): { path: string } | { error: string } {
  const native = nativeBinary(ports);
  if (!("error" in native) || native.checkout === undefined) return native;
  const { error, checkout } = native;
  const exe = ports.platform === "win32" ? "notcho.exe" : "notcho";
  const built = ["release", "debug"].map((profile) => join(checkout, "target", profile, exe)).find((path) => ports.exists(path));
  return built ? { path: built } : { error: `${error}; build one with cargo build -p notcho-cli in ${checkout}` };
}
