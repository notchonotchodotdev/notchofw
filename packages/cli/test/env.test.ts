import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { ENV_TYPES, envFindings, writeEnvTypes } from "../src/env.ts";
import { fakePorts } from "./fakes.ts";

const root = join("/", "Users", "me", "my plugin");
const project = (files: Record<string, string>, env: Record<string, string> = {}) =>
  fakePorts({ cwd: root, env, files: Object.fromEntries(Object.entries(files).map(([name, text]) => [join(root, name), text])) });

describe("envFindings", () => {
  it("warns of each public name that looks like a secret, in every env file", () => {
    // Listed out of name order; findings come in it.
    const fake = project({
      ".env.example": "NOTCHO_PUBLIC_TOKEN=\nNOTCHO_PUBLIC_DB_PASSWORD=\nNOTCHO_PUBLIC_SECRETS_URL=\nNOTCHO_PUBLIC_URL=",
      ".env": "NOTCHO_PUBLIC_API_KEY=x\nNOTCHO_PUBLIC_KEYBOARD=fine\nSERVER_SIDE_API_KEY=server only",
      "notcho.json": "{}",
    });
    const secret = (name: string) =>
      `${name} looks like a secret, but every NOTCHO_PUBLIC_ variable is bundled into the plugin, where anyone can read it: keep secrets on a server`;
    expect(envFindings(root, fake.ports)).toEqual([
      { level: "warning", file: ".env", message: secret("NOTCHO_PUBLIC_API_KEY") },
      { level: "warning", file: ".env.example", message: secret("NOTCHO_PUBLIC_TOKEN") },
      { level: "warning", file: ".env.example", message: secret("NOTCHO_PUBLIC_DB_PASSWORD") },
      { level: "warning", file: ".env.example", message: secret("NOTCHO_PUBLIC_SECRETS_URL") },
    ]);
  });

  it("reports a line it can't read, with its line", () => {
    const fake = project({ ".env.production.local": "A=1\nnope" });
    expect(envFindings(root, fake.ports)).toEqual([
      { level: "error", file: ".env.production.local", line: 2, message: "expected NAME=value" },
    ]);
  });

  it("reads only files named .env or .env.<something>, not folders", () => {
    const fake = project({ ".envrc": "oops", env: "oops", "my.env": "oops", ".env.d/x": "oops", "src/.env": "oops" });
    expect(envFindings(root, fake.ports)).toEqual([]);
  });
});

describe("writeEnvTypes", () => {
  it("types every public name of the env files and the shell as an optional string, in name order", () => {
    const fake = project(
      { ".env": "NOTCHO_PUBLIC_B=1\nPRIVATE=2", ".env.staging": "NOTCHO_PUBLIC_A=1\nNOTCHO_PUBLIC_B=2", ".env.broken": "nope" },
      { NOTCHO_PUBLIC_C: "shell", HOME: "/home/me" },
    );
    writeEnvTypes(root, fake.ports);
    expect(fake.files.get(join(root, ...ENV_TYPES.split("/")))).toBe(
      [
        "// Written by notcho build and notcho types from the .env files: each NOTCHO_PUBLIC_ variable is inlined into the",
        "// bundle, and undefined in a mode that doesn't set it. Nothing else of process is in the sandbox.",
        "declare const process: {",
        "  readonly env: {",
        "    readonly NOTCHO_PUBLIC_A?: string;",
        "    readonly NOTCHO_PUBLIC_B?: string;",
        "    readonly NOTCHO_PUBLIC_C?: string;",
        "  };",
        "};",
        "",
      ].join("\n"),
    );
  });

  it("declares an empty env without env files, so any read is a type error", () => {
    const fake = project({});
    writeEnvTypes(root, fake.ports);
    expect(fake.files.get(join(root, ".notcho", "env.d.ts"))).toContain("  readonly env: {\n  };\n");
  });
});
