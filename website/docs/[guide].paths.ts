import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

// Rendered from their content, not included, so their links stay relative to docs/ as on GitHub.
const DOCS_DIR = fileURLToPath(new URL("../../docs/", import.meta.url));

export default {
  paths: () =>
    readdirSync(DOCS_DIR)
      .filter((file) => file.endsWith(".md"))
      .map((file) => ({ params: { guide: file.slice(0, -".md".length) }, content: readFileSync(`${DOCS_DIR}${file}`, "utf8") })),
};
