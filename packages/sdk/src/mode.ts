// `notcho build` replaces this with the mode it builds in (spec §18), so `if (isDevelopment)` code drops from others.
declare const __NOTCHO_MODE__: string | undefined;

/** The mode the plugin was built in: `"development"` under `notcho dev` and `notcho test`, `"production"` by default, or `--mode`'s. */
export const mode: string = typeof __NOTCHO_MODE__ === "string" ? __NOTCHO_MODE__ : "production";

/** Whether the plugin was built in the development mode, for code only `notcho dev` and tests should run. */
export const isDevelopment: boolean = mode === "development";
