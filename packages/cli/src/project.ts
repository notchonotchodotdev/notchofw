import { dirname, join } from "node:path";
import type { Ports } from "./ports.ts";

export const MANIFEST = "notcho.json";

/** The plugin project containing `ports.cwd`: the nearest folder, from there upwards, with a notcho.json. */
export function findProject(ports: Ports): string | undefined {
  for (let dir = ports.cwd; ; dir = dirname(dir)) {
    if (ports.exists(join(dir, MANIFEST))) return dir;
    if (dirname(dir) === dir) return undefined;
  }
}
