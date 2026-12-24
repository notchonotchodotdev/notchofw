import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { EXIT } from "../src/cli.ts";
import { typesCommand } from "../src/types.ts";
import { fakePorts } from "./fakes.ts";

const root = join("/", "Users", "me", "my plugin");
const libs: Record<string, string> = {
  "lib.es2023.d.ts": '/// <reference lib="es5" />\ninterface A {}',
  "lib.es5.d.ts": "declare function eval(x: string): any;\ninterface B {}",
};

function types(typescript: boolean) {
  const fake = fakePorts({ cwd: root, files: { [join(root, "notcho.json")]: "{}" } });
  fake.ports.typescriptLib = async (dir) => (typescript && dir === root ? (file) => libs[file] as string : undefined);
  return fake;
}

const run = (fake: ReturnType<typeof types>) =>
  typesCommand(fake.ports).run({ project: root, projects: [root], flags: new Set(), operands: [] });

describe("notcho types (spec §18)", () => {
  it("is described for --help", () => {
    const command = typesCommand(types(true).ports);
    expect(command.name).toBe("types");
    expect(command.summary).toBe("write .notcho/es2023.d.ts, the sandbox's library tsconfig.json compiles against (build writes it too)");
    expect(command.flags).toEqual({});
    expect(command.operands).toBeUndefined();
  });

  it("writes the sandbox's ES2023 library from the project's TypeScript, as build does", async () => {
    const fake = types(true);
    expect(await run(fake)).toBe(EXIT.ok);
    expect(fake.files.get(join(root, ".notcho", "es2023.d.ts"))).toBe("interface B {}\ninterface A {}\n");
    expect(fake.out).toEqual(["notcho types: wrote .notcho/es2023.d.ts"]);
  });

  it("fails, saying to install, when the project has no TypeScript", async () => {
    const fake = types(false);
    expect(await run(fake)).toBe(EXIT.failure);
    expect(fake.files.has(join(root, ".notcho", "es2023.d.ts"))).toBe(false);
    expect(fake.err).toEqual(["notcho types: TypeScript isn't installed in this project: add it to devDependencies and run bun install"]);
  });
});
