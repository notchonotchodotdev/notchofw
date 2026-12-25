import { dirname, join, posix } from "node:path";
import { parse } from "@babel/parser";
import type { ImportDeclaration, ImportSpecifier, Node } from "@babel/types";
import type { Command } from "./cli.ts";
import { EXIT } from "./cli.ts";
import { unifiedDiff } from "./diff.ts";
import type { Ports } from "./ports.ts";
import { inProject } from "./project.ts";
import { closest } from "./suggest.ts";

const TITLE = "notcho add";
const UI = "@notcho/ui";
/** Where the copies go, project-relative. */
const COPIES = "src/components/ui";

/** A component in @notcho/ui's registry.json: its source files in the package and the components it uses (docs/ui.md). */
interface Entry {
  name: string;
  files: string[];
  dependencies: string[];
}

/** The installed @notcho/ui's folder: in node_modules of the project or a folder above it, as Node finds packages. */
export function findUi(project: string, ports: Ports): string | undefined {
  for (let dir = project; ; dir = dirname(dir)) {
    const folder = join(dir, "node_modules", "@notcho", "ui");
    if (ports.exists(join(folder, "package.json"))) return folder;
    if (dirname(dir) === dir) return undefined;
  }
}

/**
 * A package source `file` (package-relative) as its copy: relative imports of the components copied with it (`local`)
 * point at their copies beside it, every other relative import at `@notcho/ui`, under a header naming `version`.
 */
export function eject(source: string, file: string, local: ReadonlySet<string>, version: string): string {
  const { body } = parse(source, { sourceType: "module", plugins: ["typescript", "jsx"] }).program;
  let text = source;
  // From the end, so the offsets of those before stay right.
  for (const node of body.reverse()) {
    const from = "source" in node ? node.source : undefined;
    if (!from?.value.startsWith(".")) continue;
    const target = posix.join(posix.dirname(file), from.value);
    const to = local.has(target) ? `./${posix.basename(target)}` : UI;
    text = text.slice(0, from.start as number) + JSON.stringify(to) + text.slice(from.end as number);
  }
  return `// Copied from ${UI} ${version} by notcho add: it's yours to edit. notcho add --diff shows what changed upstream.\n${merged(text)}`;
}

/**
 * `text` with each run of adjacent named imports from @notcho/ui merged as the project's `biome check` organizes them:
 * one type-only import, then one value import, each with its names in Biome's order.
 */
function merged(text: string): string {
  const runs: ImportDeclaration[][] = [];
  let adjacent = false;
  for (const node of parse(text, { sourceType: "module", plugins: ["typescript", "jsx"] }).program.body) {
    const named =
      node.type === "ImportDeclaration" &&
      node.source.value === UI &&
      node.specifiers.length > 0 &&
      node.specifiers.every((specifier) => specifier.type === "ImportSpecifier");
    if (named && adjacent) (runs.at(-1) as ImportDeclaration[]).push(node);
    else if (named) runs.push([node]);
    adjacent = named;
  }
  const slice = (node: Node) => text.slice(node.start as number, node.end as number);
  const declaration = (kind: string, run: ImportDeclaration[]) => {
    const names = run
      .flatMap((node) => node.specifiers as ImportSpecifier[])
      .sort((a, b) => slice(a.imported).localeCompare(slice(b.imported)))
      .map(slice);
    return names.length === 0 ? [] : [`import ${kind}{ ${names.join(", ")} } from "${UI}";`];
  };
  for (const run of runs.reverse()) {
    // shortcut: @notcho/ui is assumed to sort after the run's other package imports, and a long merged import stays on
    // one line; both hold for @notcho/ui's components (its sources only import @notcho/sdk), not for any source.
    const types = run.filter((node) => node.importKind === "type");
    const values = run.filter((node) => !types.includes(node));
    const imports = [...declaration("type ", types), ...declaration("", values)];
    text = text.slice(0, (run[0] as Node).start as number) + imports.join("\n") + text.slice((run.at(-1) as Node).end as number);
  }
  return text;
}

/** A name as the user may type it: any case, dashes optional (`inline-alert`, `InlineAlert`). */
const typed = (name: string) => name.toLowerCase().replaceAll("-", "");
/** A component's name as it is listed: `inline-alert`. */
const listed = (name: string) => name.replace(/(?<=.)([A-Z])/g, "-$1").toLowerCase();

/** `notcho add <components...>`: copies @notcho/ui components' source into the project to own (§18, ADR 0019). */
export function addCommand(ports: Ports): Command {
  return {
    name: "add",
    summary: `copy ${UI} components into ${COPIES}, to own and edit`,
    flags: {
      "--dry-run": "print the files it would write, and write none",
      "--overwrite": "replace the named components' files that are already there",
      "--diff": `show how your copies differ from the installed ${UI}, and write none`,
    },
    operands: { usage: "<components...>", summary: "the components to copy, e.g. section toast, with the ones they use" },
    async run({ project, flags, operands }) {
      if (operands.length === 0) {
        ports.err(`${TITLE}: name the components to copy, e.g. notcho add section`);
        ports.err(`Run ${TITLE} --help for its usage.`);
        return EXIT.usage;
      }
      const ui = findUi(project, ports);
      if (ui === undefined) {
        ports.err(`${TITLE}: ${UI} isn't installed in this project: run bun add ${UI}, then notcho add again`);
        return EXIT.failure;
      }
      const read = (file: string) => ports.readText(join(ui, file)) as string;
      const { version } = JSON.parse(read("package.json")) as { version: string };
      const { components } = JSON.parse(read("registry.json")) as { components: Entry[] };

      // Each component to copy, whether it was named (not just used by one), named ones first in the order given.
      const copied = new Map<Entry, boolean>();
      const take = (entry: Entry, named: boolean) => {
        if (copied.has(entry)) return void (named && copied.set(entry, true));
        copied.set(entry, named);
        for (const dependency of entry.dependencies) take(components.find((c) => c.name === dependency) as Entry, false);
      };
      for (const name of operands) {
        const entry = components.find((c) => typed(c.name) === typed(name));
        if (entry === undefined) {
          const names = components.map((c) => listed(c.name));
          const hint = closest(listed(name), names);
          ports.err(`${TITLE}: ${UI} has no component "${name}".${hint === undefined ? "" : ` Did you mean "${hint}"?`}`);
          ports.err(`Its components: ${names.join(", ")}`);
          return EXIT.usage;
        }
        take(entry, true);
      }

      const local = new Set([...copied.keys()].flatMap((entry) => entry.files));
      const copies = [...copied].flatMap(([entry, named]) =>
        entry.files.map((file) => ({
          file,
          name: listed(entry.name),
          path: `${COPIES}/${posix.basename(file)}`,
          text: eject(read(file), file, local, version),
          named,
        })),
      );
      const current = (path: string) => ports.readText(inProject(project, path));

      if (flags.has("--diff")) {
        for (const { file, name, path, text } of copies) {
          const mine = current(path);
          if (mine === undefined) ports.out(`${TITLE}: ${path} isn't there: notcho add ${name} copies it`);
          else {
            const diff = unifiedDiff(mine, text, path, `${UI} ${version} ${file}`);
            if (diff.length === 0) ports.out(`${TITLE}: ${path} is the same as ${UI} ${version}`);
            for (const line of diff) ports.out(line);
          }
        }
        return EXIT.ok;
      }

      const blocked = copies.filter(({ path, named }) => named && !flags.has("--overwrite") && current(path) !== undefined);
      for (const { path } of blocked) ports.err(`${TITLE}: ${path} is already there: pass --overwrite to replace it`);
      if (blocked.length > 0) return EXIT.failure;

      for (const { path, text, named } of copies) {
        // A component that one named uses and the project already has is the user's: replace it only when named.
        if (!named && current(path) !== undefined) {
          ports.out(`${TITLE}: kept ${path}, which is already there (name it to replace it)`);
          continue;
        }
        if (!flags.has("--dry-run")) ports.writeText(inProject(project, path), text);
        ports.out(`${TITLE}: ${flags.has("--dry-run") ? "would write" : "wrote"} ${path}`);
      }
      return EXIT.ok;
    },
  };
}
