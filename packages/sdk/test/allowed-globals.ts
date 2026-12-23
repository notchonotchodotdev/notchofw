import { readFileSync } from "node:fs";

/** The sandbox's globals, read from its source of truth (`ALLOWED_GLOBALS` in quickjs.rs, spec §11.6). */
export const allowedGlobals: readonly string[] = [
  ...(
    readFileSync(new URL("../../../crates/notcho-sandbox/src/quickjs.rs", import.meta.url), "utf8").match(
      /const ALLOWED_GLOBALS[^;]*;/,
    )?.[0] ?? ""
  ).matchAll(/"(\w+)"/g),
].map(([, name]) => name as string);
