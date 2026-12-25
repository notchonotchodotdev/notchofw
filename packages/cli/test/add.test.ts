import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { addCommand, eject, findUi } from "../src/add.ts";
import { EXIT, main } from "../src/cli.ts";
import { fakePorts } from "./fakes.ts";

// Absolute on every OS (with the drive on Windows, and its separators), with a space.
const root = resolve("/", "Users", "me", "my plugin");
const ui = join(root, "node_modules", "@notcho", "ui");
const mine = (file: string) => join(root, "src", "components", "ui", file);
const HEADER = "// Copied from @notcho/ui 1.4.0 by notcho add: it's yours to edit. notcho add --diff shows what changed upstream.";

const registry = {
  version: 1,
  components: [
    { name: "Card", files: ["src/components/card.tsx"], dependencies: [] },
    { name: "InlineAlert", files: ["src/components/inline-alert.tsx"], dependencies: [] },
    { name: "Section", files: ["src/components/section.tsx"], dependencies: ["Card"] },
    { name: "Toast", files: ["src/components/toast.tsx"], dependencies: ["InlineAlert", "Card"] },
  ],
};

const sources: Record<string, string> = {
  "card.tsx": 'import type { LayoutProps } from "../layout.ts";\nexport const Card = 1;\n',
  "inline-alert.tsx": 'import { useTheme } from "../provider.tsx";\nexport const InlineAlert = 2;\n',
  "section.tsx": 'import { Stack } from "@notcho/sdk";\nimport { Card } from "./card.tsx";\nexport const Section = 3;\n',
  "toast.tsx": 'import { InlineAlert } from "./inline-alert.tsx";\nimport { Card } from "./card.tsx";\nexport const Toast = 4;\n',
};

function project(files: Record<string, string> = {}, installed = true) {
  const packageFiles: Record<string, string> = {
    [join(ui, "package.json")]: '{ "name": "@notcho/ui", "version": "1.4.0" }',
    [join(ui, "registry.json")]: JSON.stringify(registry),
  };
  for (const [name, text] of Object.entries(sources)) packageFiles[join(ui, "src", "components", name)] = text;
  return fakePorts({ cwd: root, files: { [join(root, "notcho.json")]: "{}", ...(installed ? packageFiles : {}), ...files } });
}

const add = (fake: ReturnType<typeof project>, operands: string[], flags: string[] = []) =>
  addCommand(fake.ports).run({ project: root, projects: [root], flags: new Set(flags), operands });

const ejected = {
  card: `${HEADER}\nimport type { LayoutProps } from "@notcho/ui";\nexport const Card = 1;\n`,
  section: `${HEADER}\nimport { Stack } from "@notcho/sdk";\nimport { Card } from "./card.tsx";\nexport const Section = 3;\n`,
};

describe("notcho add (spec §18)", () => {
  it("is described for --help", () => {
    const command = addCommand(project().ports);
    expect(command.name).toBe("add");
    expect(command.summary).toBe("copy @notcho/ui components into src/components/ui, to own and edit");
    expect(command.flags).toEqual({
      "--dry-run": "print the files it would write, and write none",
      "--overwrite": "replace the named components' files that are already there",
      "--diff": "show how your copies differ from the installed @notcho/ui, and write none",
    });
    expect(command.operands).toEqual({
      usage: "<components...>",
      summary: "the components to copy, e.g. section toast, with the ones they use",
    });
  });

  it("copies a component with the components it uses, rewriting the package's own imports to @notcho/ui", async () => {
    const fake = project();
    expect(await add(fake, ["section"])).toBe(EXIT.ok);
    expect(fake.files.get(mine("section.tsx"))).toBe(ejected.section);
    expect(fake.files.get(mine("card.tsx"))).toBe(ejected.card);
    expect(fake.out).toEqual(["notcho add: wrote src/components/ui/section.tsx", "notcho add: wrote src/components/ui/card.tsx"]);
    expect(fake.err).toEqual([]);
  });

  it("copies several at once, a dependency they share only once, and takes names in any case, dashes optional", async () => {
    const fake = project();
    expect(await add(fake, ["Section", "toast", "card", "INLINEALERT"])).toBe(EXIT.ok);
    expect(fake.out).toEqual([
      "notcho add: wrote src/components/ui/section.tsx",
      "notcho add: wrote src/components/ui/card.tsx",
      "notcho add: wrote src/components/ui/toast.tsx",
      "notcho add: wrote src/components/ui/inline-alert.tsx",
    ]);
    expect(fake.files.get(mine("toast.tsx"))).toContain(
      'import { InlineAlert } from "./inline-alert.tsx";\nimport { Card } from "./card.tsx";',
    );
    expect(fake.files.get(mine("inline-alert.tsx"))).toContain('import { useTheme } from "@notcho/ui";');
    expect(await add(project(), ["inline-alert"])).toBe(EXIT.ok);
  });

  it("suggests the closest component for an unknown name, lists them all, and writes nothing", async () => {
    const fake = project();
    expect(await add(fake, ["card", "sectoin"])).toBe(EXIT.usage);
    expect(fake.err).toEqual([
      'notcho add: @notcho/ui has no component "sectoin". Did you mean "section"?',
      "Its components: card, inline-alert, section, toast",
    ]);
    expect(fake.files.has(mine("card.tsx"))).toBe(false);

    const far = project();
    expect(await add(far, ["carousel"])).toBe(EXIT.usage);
    expect(far.err[0]).toBe('notcho add: @notcho/ui has no component "carousel".');
  });

  it("needs a component name", async () => {
    const fake = project();
    expect(await add(fake, [])).toBe(EXIT.usage);
    expect(fake.err).toEqual(["notcho add: name the components to copy, e.g. notcho add section", "Run notcho add --help for its usage."]);
  });

  it("explains how to install @notcho/ui when the project doesn't have it", async () => {
    const fake = project({}, false);
    expect(await add(fake, ["card"])).toBe(EXIT.failure);
    expect(fake.err).toEqual(["notcho add: @notcho/ui isn't installed in this project: run bun add @notcho/ui, then notcho add again"]);
  });

  it("refuses to replace a named component's file without --overwrite, naming it, and writes nothing", async () => {
    const fake = project({ [mine("section.tsx")]: "my section" });
    expect(await add(fake, ["section", "toast"])).toBe(EXIT.failure);
    expect(fake.err).toEqual(["notcho add: src/components/ui/section.tsx is already there: pass --overwrite to replace it"]);
    expect(fake.files.get(mine("section.tsx"))).toBe("my section");
    expect(fake.files.has(mine("card.tsx"))).toBe(false);
    expect(fake.out).toEqual([]);
  });

  it("replaces it with --overwrite, but keeps a component it uses that is already there", async () => {
    const fake = project({ [mine("section.tsx")]: "my section", [mine("card.tsx")]: "my card" });
    expect(await add(fake, ["section"], ["--overwrite"])).toBe(EXIT.ok);
    expect(fake.files.get(mine("section.tsx"))).toBe(ejected.section);
    expect(fake.files.get(mine("card.tsx"))).toBe("my card");
    expect(fake.out).toEqual([
      "notcho add: wrote src/components/ui/section.tsx",
      "notcho add: kept src/components/ui/card.tsx, which is already there (name it to replace it)",
    ]);
  });

  it("refuses a used component's file that is already there once it is named too", async () => {
    const fake = project({ [mine("card.tsx")]: "my card" });
    expect(await add(fake, ["section", "card"])).toBe(EXIT.failure);
    expect(fake.err).toEqual(["notcho add: src/components/ui/card.tsx is already there: pass --overwrite to replace it"]);
  });

  it("keeps a used component that is already there without --overwrite, too", async () => {
    const fake = project({ [mine("card.tsx")]: "my card" });
    expect(await add(fake, ["section"])).toBe(EXIT.ok);
    expect(fake.files.get(mine("card.tsx"))).toBe("my card");
  });

  it("prints what it would write for --dry-run, and writes nothing", async () => {
    const fake = project({ [mine("card.tsx")]: "my card" });
    const before = new Map(fake.files);
    expect(await add(fake, ["section"], ["--dry-run"])).toBe(EXIT.ok);
    expect(fake.files).toEqual(before);
    expect(fake.out).toEqual([
      "notcho add: would write src/components/ui/section.tsx",
      "notcho add: kept src/components/ui/card.tsx, which is already there (name it to replace it)",
    ]);
  });

  it("shows how an edited copy differs from the installed version for --diff, and writes nothing", async () => {
    const edited = ejected.section.replace("Section = 3", "Section = 30");
    const fake = project({ [mine("section.tsx")]: edited, [mine("card.tsx")]: ejected.card });
    expect(await add(fake, ["section"], ["--diff"])).toBe(EXIT.ok);
    expect(fake.files.get(mine("section.tsx"))).toBe(edited);
    expect(fake.out).toEqual([
      "--- src/components/ui/section.tsx",
      "+++ @notcho/ui 1.4.0 src/components/section.tsx",
      "@@ -1,5 +1,5 @@",
      ` ${HEADER}`,
      ' import { Stack } from "@notcho/sdk";',
      ' import { Card } from "./card.tsx";',
      "-export const Section = 30;",
      "+export const Section = 3;",
      " ",
      "notcho add: src/components/ui/card.tsx is the same as @notcho/ui 1.4.0",
    ]);
  });

  it("says which copies --diff can't compare because they aren't there", async () => {
    const fake = project();
    expect(await add(fake, ["card"], ["--diff"])).toBe(EXIT.ok);
    expect(fake.out).toEqual(["notcho add: src/components/ui/card.tsx isn't there: notcho add card copies it"]);
  });

  it("runs from a subfolder of the project", async () => {
    const fake = project();
    fake.ports.cwd = join(root, "src", "deep folder");
    expect(await main(["add", "card"], [addCommand(fake.ports)], fake.ports)).toBe(EXIT.ok);
    expect(fake.files.get(mine("card.tsx"))).toBe(ejected.card);
  });
});

describe("findUi", () => {
  it("finds @notcho/ui in the project's node_modules, or a folder above it, as Node resolves packages", () => {
    const above = join(resolve("/", "Users", "me"), "node_modules", "@notcho", "ui");
    const { ports } = fakePorts({ files: { [join(above, "package.json")]: "{}" } });
    expect(findUi(root, ports)).toBe(above);
    expect(findUi(root, fakePorts().ports)).toBeUndefined();
    // A folder without a package.json isn't an installed package.
    expect(findUi(root, fakePorts({ files: { [join(root, "node_modules", "@notcho", "ui", "x.ts")]: "" } }).ports)).toBeUndefined();
  });
});

describe("eject", () => {
  const local = new Set(["src/components/card.tsx"]);

  it("leaves package imports, and points copied components at their copies", () => {
    const source = 'import { a } from "@notcho/sdk";\nimport { Card } from "./card.tsx";\n';
    expect(eject(source, "src/components/section.tsx", local, "1.0.0")).toContain(source);
  });

  it("points every other relative import, export and re-export at @notcho/ui", () => {
    const source = [
      'import { x } from "../theme.ts";',
      'import "./side-effect.ts";',
      'export { y } from "../variants.ts";',
      'export * from "./badge.tsx";',
      "export const z = 1;",
      "",
    ].join("\n");
    expect(eject(source, "src/components/section.tsx", local, "1.0.0").split("\n").slice(1)).toEqual([
      'import { x } from "@notcho/ui";',
      'import "@notcho/ui";',
      'export { y } from "@notcho/ui";',
      'export * from "@notcho/ui";',
      "export const z = 1;",
      "",
    ]);
  });

  it("merges the imports it points at @notcho/ui, as the project's Biome organizes them", () => {
    const source = [
      'import { Stack } from "@notcho/sdk";',
      'import { variants } from "../variants.ts";',
      'import { type Theme, useTheme as theme } from "../provider.tsx";',
      'import { Layout } from "../layout.ts";',
      'import { Card } from "./card.tsx";',
      "",
    ].join("\n");
    expect(eject(source, "src/components/section.tsx", local, "1.0.0").split("\n").slice(1)).toEqual([
      'import { Stack } from "@notcho/sdk";',
      'import { Layout, type Theme, useTheme as theme, variants } from "@notcho/ui";',
      'import { Card } from "./card.tsx";',
      "",
    ]);
  });

  it("merges type-only imports with each other, before the value imports, never with them", () => {
    const source = [
      'import { e } from "../e.ts";',
      'import type { B } from "../b.ts";',
      'import type { A } from "../a.ts";',
      'import { c } from "../c.ts";',
      'import type { D } from "../d.ts";',
      "",
    ].join("\n");
    expect(eject(source, "src/components/section.tsx", local, "1.0.0").split("\n").slice(1)).toEqual([
      'import type { A, B, D } from "@notcho/ui";',
      'import { c, e } from "@notcho/ui";',
      "",
    ]);
  });

  it("puts a lone type-only import before a lone value import", () => {
    const source = 'import { c } from "../c.ts";\nimport type { D } from "../d.ts";\n';
    expect(eject(source, "src/components/section.tsx", local, "1.0.0").split("\n").slice(1)).toEqual([
      'import type { D } from "@notcho/ui";',
      'import { c } from "@notcho/ui";',
      "",
    ]);
  });

  it("merges each run of imports in a file", () => {
    const source =
      'import { b } from "../b.ts";\nimport { a } from "../a.ts";\nconst x = 1;\nimport { d } from "../d.ts";\nimport { c } from "../c.ts";\n';
    expect(eject(source, "src/components/section.tsx", local, "1.0.0").split("\n").slice(1)).toEqual([
      'import { a, b } from "@notcho/ui";',
      "const x = 1;",
      'import { c, d } from "@notcho/ui";',
      "",
    ]);
  });

  it("merges only adjacent named imports: not across other code, nor side-effect, default or namespace imports, nor exports", () => {
    const source = [
      'import { a } from "../a.ts";',
      "const x = 1;",
      'import { b } from "../b.ts";',
      'import "../side.ts";',
      'import { c } from "../c.ts";',
      'import * as d from "../d.ts";',
      'import e from "../e.ts";',
      'export { f } from "../f.ts";',
      'import { g } from "../g.ts";',
      'import h, { i } from "../h.ts";',
      "",
    ].join("\n");
    expect(eject(source, "src/components/section.tsx", local, "1.0.0").split("\n").slice(1)).toEqual(
      source.replaceAll(/"\.\.\/\w+\.ts"/g, '"@notcho/ui"').split("\n"),
    );
  });

  it("resolves a copied component's path from a nested file with forward slashes on every OS", () => {
    const nested = 'import { Card } from "../card.tsx";\n';
    expect(eject(nested, "src/components/inner/chip.tsx", local, "1.0.0")).toContain('import { Card } from "./card.tsx";');
  });

  it("parses TypeScript and JSX", () => {
    const source = 'import { Card } from "./card.tsx";\nconst f = <T,>(x: T) => <Card>{x as string}</Card>;\n';
    expect(eject(source, "src/components/section.tsx", local, "1.0.0")).toContain(source);
  });
});
