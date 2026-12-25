import { dirname, join } from "node:path";
import { ENTRIES } from "@notcho/test/bundling";
import type { Ports } from "./ports.ts";

export const MANIFEST = "notcho.json";
/** Where `notcho build` writes the bundle, its source map and the packaged manifest (§12.1). */
export const OUT_DIR = "dist";
export const BUNDLE = `${OUT_DIR}/index.js`;
/** The manifest with the build section, as it goes into the package. */
export const PACKAGED_MANIFEST = `${OUT_DIR}/${MANIFEST}`;
export { ENTRIES };

/** A project-relative forward-slash path as a native absolute one. */
export const inProject = (project: string, path: string) => join(project, ...path.split("/"));

/** The project's entry point (project-relative), if it has one. */
export const findEntry = (project: string, ports: Ports) => ENTRIES.find((entry) => ports.exists(inProject(project, entry)));

/** The plugin project containing `start`: the nearest folder, from there upwards, with a notcho.json. */
export function findProject(start: string, ports: Ports): string | undefined {
  for (let dir = start; ; dir = dirname(dir)) {
    if (ports.exists(join(dir, MANIFEST))) return dir;
    if (dirname(dir) === dir) return undefined;
  }
}

/** A JSON object (a manifest, a package.json), or undefined for anything else, for the caller to explain. */
export function parseObject(text: string | undefined): Record<string, unknown> | undefined {
  try {
    const value: unknown = JSON.parse(text ?? "");
    return typeof value === "object" && value !== null && !Array.isArray(value) ? (value as Record<string, unknown>) : undefined;
  } catch {
    return undefined;
  }
}
