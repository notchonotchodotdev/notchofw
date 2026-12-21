import { isAbsolute, matchesGlob, posix, relative } from "node:path";

export const toPosix = (path: string): string => path.replaceAll("\\", "/");

/** Forward-slash path of `file` relative to `root`, or null if it is outside the root (or is the root). */
export function relativeToRoot(file: string, root: string): string | null {
  if (!isAbsolute(file)) return toPosix(file);
  const rel = toPosix(relative(root, file));
  if (rel === "" || rel === ".." || rel.startsWith("../") || isAbsolute(rel)) return null;
  return rel;
}

export const matchesAny = (path: string, globs: readonly string[]): boolean =>
  globs.some((glob) => matchesGlob(posix.normalize(toPosix(path)), glob));
