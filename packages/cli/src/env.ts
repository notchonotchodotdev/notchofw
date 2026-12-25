import { EnvSyntaxError, PUBLIC_PREFIX, parseEnv } from "@notcho/test/environment";
import type { Finding } from "./findings.ts";
import type { Ports } from "./ports.ts";
import { inProject } from "./project.ts";

/** The types of the variables a bundle inlines, which `tsconfig.src.json` lists. */
export const ENV_TYPES = ".notcho/env.d.ts";
/** `.env`, `.env.local`, `.env.<mode>`, `.env.<mode>.local`, and `.env.example`, which lists the names to set. */
const ENV_FILE = /^\.env(?:\..+)?$/;
/** A name part that suggests a secret, which a bundle must never hold. */
const SECRET = /(?:^|_)(?:KEY|TOKEN|SECRET|PASSWORD)S?(?:_|$)/;

/** Each env file in the project's folder, in name order, with its variables or why it can't be read. */
function envFiles(project: string, ports: Ports): { file: string; values: Record<string, string> | EnvSyntaxError }[] {
  return ports
    .list(project)
    .filter(({ name, kind }) => kind === "file" && ENV_FILE.test(name))
    .map(({ name }) => name)
    .sort()
    .map((file) => {
      try {
        return { file, values: parseEnv(ports.readText(inProject(project, file)) as string, file) };
      } catch (error) {
        return { file, values: error as EnvSyntaxError };
      }
    });
}

/** What `notcho validate` says about the env files: a line it can't read, and a public name that looks like a secret. */
export function envFindings(project: string, ports: Ports): Finding[] {
  const findings: Finding[] = [];
  for (const { file, values } of envFiles(project, ports)) {
    if (values instanceof EnvSyntaxError) {
      findings.push({ level: "error", file, line: values.line, message: values.reason });
      continue;
    }
    for (const name of Object.keys(values).filter((name) => name.startsWith(PUBLIC_PREFIX))) {
      if (!SECRET.test(name)) continue;
      const message = `${name} looks like a secret, but every ${PUBLIC_PREFIX} variable is bundled into the plugin, where anyone can read it: keep secrets on a server`;
      findings.push({ level: "warning", file, message });
    }
  }
  return findings;
}

/** Writes `.notcho/env.d.ts`: `process.env` with every NOTCHO_PUBLIC_ name the env files or the shell set, each optional, since a mode may not set it. */
export function writeEnvTypes(project: string, ports: Ports): void {
  const names = new Set(Object.keys(ports.env).filter((name) => name.startsWith(PUBLIC_PREFIX)));
  for (const { values } of envFiles(project, ports)) {
    if (!(values instanceof EnvSyntaxError)) for (const name of Object.keys(values)) if (name.startsWith(PUBLIC_PREFIX)) names.add(name);
  }
  const fields = [...names].sort().map((name) => `    readonly ${name}?: string;\n`);
  const text = [
    "// Written by notcho build and notcho types from the .env files: each NOTCHO_PUBLIC_ variable is inlined into the\n",
    "// bundle, and undefined in a mode that doesn't set it. Nothing else of process is in the sandbox.\n",
    "declare const process: {\n",
    "  readonly env: {\n",
    ...fields,
    "  };\n",
    "};\n",
  ].join("");
  ports.writeText(inProject(project, ENV_TYPES), text);
}
