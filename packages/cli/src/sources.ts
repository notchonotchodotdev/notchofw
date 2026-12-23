import { dirname, join, relative, sep } from "node:path";
import traverse, { type NodePath } from "@babel/traverse";
import type { File, JSXOpeningElement, Node } from "@babel/types";
import type { Finding } from "./findings.ts";
import { at, parseModule } from "./parse.ts";
import { permissionFor, type Use } from "./permissions.ts";

const SDK = "@notcho/sdk";
const EXTENSIONS = [".tsx", ".ts", ".jsx", ".js"];

/** What a name refers to: a path into the SDK's exports ([] is the SDK itself), or a project module's namespace. */
type Ref = { sdk: readonly string[] } | { module: string };
/** Where a module's name comes from: a module (the SDK, or a project file) and its export there ("*" for all of it). */
type Origin = { from: string; name: string };

interface Module {
  ast: File;
  /** Imported bindings by local name. */
  imports: Map<string, Origin>;
  /** Exports by exported name, of the imported or re-exported kind; local declarations aren't tracked. */
  exports: Map<string, Origin | { local: string }>;
  /** Modules re-exported with `export * from`. */
  stars: string[];
}

export interface SourceAnalysis {
  uses: Use[];
  /** Accessibility errors and files that don't parse. */
  findings: Finding[];
}

/**
 * Follows the project's modules from `entry` and finds the permissioned APIs they use and the icon-only
 * Buttons without an accessibility label (§18, §19), through alias imports, namespaces and re-exports.
 * shortcut: an SDK object passed around as a value (`const n = notch`) is not followed; at worst that
 * misses an error the runtime still raises, or warns about a permission that is used.
 */
export function analyseSources(project: string, entry: string, read: (path: string) => string | undefined): SourceAnalysis {
  const modules = new Map<string, Module>();
  const findings: Finding[] = [];
  const display = (file: string) => relative(project, file).split(sep).join("/");

  const loaded = new Set<string>();
  /** Parses a module on first sight and records its imports and exports; false if it doesn't exist. */
  const load = (file: string): boolean => {
    if (loaded.has(file)) return true;
    const code = read(file);
    if (code === undefined) return false;
    loaded.add(file);
    const ast = parseModule(code, display(file));
    if (!("program" in ast)) {
      findings.push(ast);
      return true;
    }
    const module: Module = { ast, imports: new Map(), exports: new Map(), stars: [] };
    modules.set(file, module);
    const resolve = (specifier: string) => (specifier === SDK ? SDK : resolveFile(dirname(file), specifier, load));
    for (const statement of ast.program.body) {
      if (statement.type === "ImportDeclaration") {
        const from = resolve(statement.source.value);
        if (from === undefined || statement.importKind === "type") continue;
        for (const s of statement.specifiers) {
          const name = s.type === "ImportSpecifier" ? exportName(s.imported) : s.type === "ImportDefaultSpecifier" ? "default" : "*";
          module.imports.set(s.local.name, { from, name });
        }
      } else if (statement.type === "ExportAllDeclaration") {
        const from = resolve(statement.source.value);
        if (from !== undefined) module.stars.push(from);
      } else if (statement.type === "ExportNamedDeclaration") {
        const from = statement.source ? resolve(statement.source.value) : undefined;
        for (const s of statement.specifiers) {
          const exported = exportName(s.exported);
          if (s.type === "ExportSpecifier") {
            const name = exportName(s.local);
            if (!statement.source) module.exports.set(exported, { local: name });
            else if (from !== undefined) module.exports.set(exported, { from, name });
          } else if (from !== undefined) module.exports.set(exported, { from, name: "*" }); // export * as name
        }
      }
    }
    return true;
  };
  load(entry);

  const origin = ({ from, name }: Origin, seen: Set<string>): Ref | undefined => {
    if (from === SDK) return { sdk: name === "*" ? [] : [name] };
    return name === "*" ? { module: from } : exported(from, name, seen);
  };
  const exported = (file: string, name: string, seen: Set<string>): Ref | undefined => {
    const key = `${file}\0${name}`;
    const module = modules.get(file);
    if (seen.has(key) || !module) return undefined;
    seen.add(key);
    const e = module.exports.get(name);
    if (e) {
      if (!("local" in e)) return origin(e, seen);
      const imported = module.imports.get(e.local);
      return imported && origin(imported, seen);
    }
    for (const star of module.stars) {
      const ref = origin({ from: star, name }, seen);
      if (ref) return ref;
    }
    return undefined;
  };
  const member = (ref: Ref, name: string): Ref | undefined =>
    "sdk" in ref ? { sdk: [...ref.sdk, name] } : exported(ref.module, name, new Set());

  const uses: Use[] = [];
  for (const [file, module] of modules) {
    const record = (path: readonly string[], node: Node) => {
      const reached = permissionFor(path);
      if (reached) uses.push({ ...reached, file: display(file), ...at(node.loc) });
    };
    traverse(module.ast, {
      ReferencedIdentifier(path) {
        const { name } = path.node;
        if (path.parentPath.isExportSpecifier()) return;
        const binding = path.scope.getBinding(name);
        if (!binding) {
          if (name === "fetch") record(["fetch"], path.node);
          return;
        }
        const imported = binding.kind === "module" ? module.imports.get(name) : undefined;
        let ref = imported && origin(imported, new Set());
        // Walk out through `a.b.c` and `<a.B>`, resolving each property.
        let outer: NodePath = path;
        for (let property = staticProperty(outer); ref && property !== undefined; property = staticProperty(outer)) {
          ref = member(ref, property);
          outer = outer.parentPath as NodePath;
        }
        if (!ref || !("sdk" in ref)) return;
        record(ref.sdk, path.node);
        if (ref.sdk.join(".") === "Button" && outer.parentPath.isJSXOpeningElement()) {
          const element = outer.parentPath.node as JSXOpeningElement;
          if (isIconOnly(element)) {
            findings.push({
              level: "error",
              file: display(file),
              ...at(element.loc),
              message: "an icon-only Button needs an accessibilityLabel for VoiceOver (spec §19)",
            });
          }
        }
      },
    });
  }
  return { uses, findings };
}

const exportName = (node: { type: string; name?: string; value?: string }) =>
  (node.type === "Identifier" ? node.name : node.value) as string;

/** The property name when `path` is the object of a static member access (`a.b`, `a["b"]`, `<a.B>`). */
function staticProperty(path: NodePath): string | undefined {
  const parent = path.parent;
  if ((parent.type === "MemberExpression" || parent.type === "OptionalMemberExpression") && parent.object === path.node) {
    if (!parent.computed && parent.property.type === "Identifier") return parent.property.name;
    if (parent.computed && parent.property.type === "StringLiteral") return parent.property.value;
  }
  if (parent.type === "JSXMemberExpression" && parent.object === path.node) return parent.property.name;
  return undefined;
}

/** An `icon` without a non-empty `label` or `accessibilityLabel`; spread props can't be seen, so they pass. */
function isIconOnly(element: JSXOpeningElement): boolean {
  const props = new Map<string, Node | null>();
  for (const attribute of element.attributes) {
    if (attribute.type === "JSXSpreadAttribute") return false;
    props.set(attribute.name.type === "JSXIdentifier" ? attribute.name.name : "", attribute.value ?? null);
  }
  const present = (name: string) => {
    if (!props.has(name)) return false;
    const value = props.get(name) as Node | null;
    const literal = value?.type === "JSXExpressionContainer" ? value.expression : value;
    return literal?.type !== "StringLiteral" || literal.value.trim() !== "";
  };
  return props.has("icon") && !present("label") && !present("accessibilityLabel");
}

/** The project file a relative specifier names, loaded on first sight; undefined for packages and missing files. */
function resolveFile(dir: string, specifier: string, load: (file: string) => boolean): string | undefined {
  if (!specifier.startsWith(".")) return undefined;
  const base = join(dir, specifier);
  const stem = base.replace(/\.[jt]sx?$/, "");
  const candidates = [base, ...EXTENSIONS.map((e) => stem + e), ...EXTENSIONS.map((e) => join(base, `index${e}`))];
  return candidates.find(load);
}
