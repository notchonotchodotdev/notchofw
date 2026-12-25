// Builds the publishable package into dist/: minified ES modules, declarations, the sandbox lib and a package.json
// whose exports point at them. Run `bun run build`; pack from dist/.
import { spawnSync } from "node:child_process";
import { copyFileSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { runtimeSizeError } from "./size.ts";

const sdk = fileURLToPath(new URL("..", import.meta.url));
const dist = join(sdk, "dist");
rmSync(dist, { recursive: true, force: true });

function run(command: string, args: string[], failure: string): void {
  if (spawnSync(command, args, { stdio: "inherit" }).status !== 0) throw new Error(failure);
}

function bundle(entrypoints: string[]): void {
  const sources = entrypoints.map((entry) => join(sdk, "src", entry));
  const options = ["--outdir", dist, "--format", "esm", "--target", "browser", "--minify", "--splitting"];
  run("bun", ["build", ...sources, ...options], "bundling the SDK failed");
}

const bytesOfJs = () =>
  readdirSync(dist)
    .filter((file) => file.endsWith(".js"))
    .reduce((total, file) => total + statSync(join(dist, file)).size, 0);

// The runtime is what every plugin bundles; sandbox-lib and messages (the CLI's) run at build time only, so they don't count.
bundle(["index.ts", "jsx-runtime.ts"]);
const sizeError = runtimeSizeError(bytesOfJs());
if (sizeError) throw new Error(sizeError);
bundle(["sandbox-lib.ts", "messages.ts"]);

// Declarations keep the repo layout under types/.
const tsc = fileURLToPath(new URL("../../../node_modules/typescript/bin/tsc", import.meta.url));
run(process.execPath, [tsc, "-p", join(sdk, "tsconfig.build.json")], "emitting the SDK declarations failed");
copyFileSync(join(sdk, "sandbox.d.ts"), join(dist, "sandbox.d.ts"));

const entry = (name: string) => ({ types: `./types/packages/sdk/src/${name}.d.ts`, default: `./${name}.js` });
const { name, version, license, type, description } = JSON.parse(readFileSync(join(sdk, "package.json"), "utf8"));
const manifest = {
  name,
  version,
  license,
  type,
  description,
  exports: {
    ".": entry("index"),
    "./jsx-runtime": entry("jsx-runtime"),
    "./jsx-dev-runtime": entry("jsx-runtime"),
    "./sandbox": { types: "./sandbox.d.ts" },
    "./sandbox-lib": entry("sandbox-lib"),
    "./messages": entry("messages"),
  },
};
writeFileSync(join(dist, "package.json"), `${JSON.stringify(manifest, null, 2)}\n`);
