// How a plugin project is bundled, shared by `notcho build` and `render` so they build the same plugin.

/** The entry point names a project may use, in the order they are looked for. */
export const ENTRIES = ["src/index.tsx", "src/index.ts", "src/index.jsx", "src/index.js"];

/** `bun build`'s flags for the sandbox: one ESM file for a browser-like target, no Node or Bun APIs. */
export const BUNDLE_FLAGS = ["--target", "browser", "--format", "esm"];
