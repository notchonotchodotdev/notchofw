import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

/** The repo's ADR folder: the site renders these files, so they stay the single source. */
export const ADR_DIR = fileURLToPath(new URL("../../docs/adr/", import.meta.url));

export interface Adr {
  name: string;
  title: string;
  content: string;
}

/** Every ADR, numbered ones in order, the template last. */
export function adrs(): Adr[] {
  return readdirSync(ADR_DIR)
    .filter((file) => file.endsWith(".md"))
    .sort((a, b) => Number(a === "template.md") - Number(b === "template.md") || a.localeCompare(b))
    .map((file) => {
      const content = readFileSync(`${ADR_DIR}${file}`, "utf8");
      const title = file === "template.md" ? "ADR template" : (/^# (.+)$/m.exec(content)?.[1] ?? file);
      return { name: file.slice(0, -".md".length), title, content };
    });
}
