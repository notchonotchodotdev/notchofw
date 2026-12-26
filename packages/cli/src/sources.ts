import { isBuiltin } from "node:module";
import { dirname, join, relative, sep } from "node:path";
import traverse, { type NodePath } from "@babel/traverse";
import type { File, Identifier, JSXElement, JSXIdentifier, JSXOpeningElement, Node } from "@babel/types";
import { buttonProblem, contrastProblem, imageAsset, nameProblem, stringProp } from "./elements.ts";
import type { Finding } from "./findings.ts";
import type { Translation } from "./locales.ts";
import { at, parseModule } from "./parse.ts";
import { permissionFor, type Use } from "./permissions.ts";
import { parseObject } from "./project.ts";
import type { Permission } from "./protocol.ts";

const SDK = "@notcho/sdk";
const EXTENSIONS = [".tsx", ".ts", ".jsx", ".js"];

/**
 * What a name refers to: a path into the SDK's exports ([] is the SDK itself), a project module's namespace, or a
 * declaration in an installed package's module (which uses whatever that module uses).
 */
type Ref = { sdk: readonly string[] } | { module: string } | { library: string };
/** A permissioned API something reaches. */
type Reached = { api: string; permission: Permission };
/** Where a module's name comes from: a module (the SDK, or a project file) and its export there ("*" for all of it). */
type Origin = { from: string; name: string };

interface Module {
  ast: File;
  /** In an installed package, not the project: its problems aren't the plugin's, and only what's used counts. */
  library: boolean;
  /** Imported bindings by local name. */
  imports: Map<string, Origin>;
  /** Exports by exported name; `export default` of a declaration isn't tracked. */
  exports: Map<string, Origin | { local: string }>;
  /** Modules re-exported with `export * from`. */
  stars: string[];
}

export interface SourceAnalysis {
  uses: Use[];
  /** The package files the sources' `Image`s show, project-relative as written. */
  assets: Asset[];
  /** Accessibility errors, what the sandbox can't load, and files that don't parse. */
  findings: Finding[];
  /** Each `t()` call with an id written as a string literal. */
  translations: Translation[];
}

export interface Asset {
  src: string;
  file: string;
  line: number;
  column: number;
}

/**
 * Follows the project's modules from `entry` and finds the permissioned APIs they use (also through the components
 * of installed packages built on the SDK, such as @notcho/ui, counted where the project uses them), the icon-only
 * Buttons without an accessibility label, the images they show (§18, §19, §10.5), through alias imports,
 * namespaces and re-exports, and what the sandbox can't load: Node built-ins and computed `import()` (§11.6).
 * shortcut: an SDK object passed around as a value (`const n = notch`) is not followed; at worst that
 * misses an error the runtime still raises, or warns about a permission that is used.
 */
export function analyseSources(project: string, entry: string, read: (path: string) => string | undefined): SourceAnalysis {
  const modules = new Map<string, Module>();
  const findings: Finding[] = [];
  const display = (file: string) => relative(project, file).split(sep).join("/");

  const loaded = new Set<string>();
  /** Parses a module on first sight and records its imports and exports; false if it doesn't exist. */
  const load = (file: string, library: boolean): boolean => {
    if (loaded.has(file)) return true;
    const code = read(file);
    if (code === undefined) return false;
    loaded.add(file);
    const ast = parseModule(code, display(file));
    if (!("program" in ast)) {
      if (!library) findings.push(ast);
      return true;
    }
    const module: Module = { ast, library, imports: new Map(), exports: new Map(), stars: [] };
    modules.set(file, module);
    const resolve = (specifier: string) => {
      if (specifier === SDK) return SDK;
      if (specifier.startsWith(".")) return resolveFile(dirname(file), specifier, (f) => load(f, library));
      const entry = packageEntry(dirname(file), specifier, read);
      return entry !== undefined && load(entry, true) ? entry : undefined;
    };
    for (const statement of ast.program.body) {
      const source = "source" in statement ? statement.source : undefined;
      const typeOnly =
        "importKind" in statement ? statement.importKind === "type" : "exportKind" in statement && statement.exportKind === "type";
      if (source && !typeOnly && !library && isBuiltin(source.value)) {
        findings.push({
          level: "error",
          file: display(file),
          ...at(statement.loc),
          message: `\`${source.value}\` is a Node built-in; plugins can't use Node APIs`,
        });
      }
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
        for (const name of declaredNames(statement.declaration)) module.exports.set(name, { local: name });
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
  load(entry, false);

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
      if (imported) return origin(imported, seen);
      return module.library ? { library: file } : undefined;
    }
    for (const star of module.stars) {
      const ref = origin({ from: star, name }, seen);
      if (ref) return ref;
    }
    return undefined;
  };
  const member = (ref: Ref, name: string): Ref | undefined => {
    if ("sdk" in ref) return { sdk: [...ref.sdk, name] };
    return "module" in ref ? exported(ref.module, name, new Set()) : ref;
  };

  /** What the identifier at `path` refers to, walking out through `a.b.c` and `<a.B>`, and the outermost member. */
  const refAt = (path: NodePath<Identifier | JSXIdentifier>, module: Module) => {
    const imported = path.scope.getBinding(path.node.name)?.kind === "module" ? module.imports.get(path.node.name) : undefined;
    let ref = imported && origin(imported, new Set());
    let outer: NodePath = path;
    for (let property = staticProperty(outer); ref && property !== undefined; property = staticProperty(outer)) {
      ref = member(ref, property);
      outer = outer.parentPath as NodePath;
    }
    return { ref, outer };
  };
  /** The SDK component a JSX element is, through `<a.B>`; undefined for anything else. */
  const componentOf = (element: NodePath<JSXElement>, module: Module) => {
    let name = element.get("openingElement").get("name") as NodePath;
    while (name.isJSXMemberExpression()) name = name.get("object");
    const { ref } = name.isJSXIdentifier() ? refAt(name, module) : { ref: undefined };
    return ref && "sdk" in ref ? ref.sdk.join(".") : undefined;
  };
  /**
   * The background behind `element` as written: the nearest enclosing SDK component's `background`; null when it can't
   * be known (another component, or none, so the notch's, which the user may set).
   */
  const backgroundOf = (element: NodePath<JSXElement>, module: Module): string | null => {
    for (let at = element.findParent((p) => p.isJSXElement()); at; at = at.findParent((p) => p.isJSXElement())) {
      const ancestor = at as NodePath<JSXElement>;
      if (componentOf(ancestor, module) === undefined) return null;
      const background = stringProp(ancestor.node.openingElement, "background");
      if (background !== undefined) return background;
    }
    return null;
  };
  /** The global `fetch` when the name isn't bound. */
  const globalFetch = (path: NodePath<Identifier | JSXIdentifier>) => path.node.name === "fetch" && !path.scope.hasBinding("fetch");

  const libraryUses = new Map<string, Reached[]>();
  /**
   * The permissioned APIs a package's module uses (and so whatever it declares), through its own components, once each.
   * shortcut: counted per module, not per declaration; @notcho/ui has one component a file, so split if a package doesn't.
   */
  const usesOf = (file: string): Reached[] => {
    const known = libraryUses.get(file);
    if (known) return known;
    const found: Reached[] = [];
    libraryUses.set(file, found); // a cycle sees what's found so far
    const module = modules.get(file) as Module;
    traverse(module.ast, {
      ReferencedIdentifier(path) {
        if (path.parentPath.isExportSpecifier()) return;
        const { ref } = refAt(path, module);
        const more = globalFetch(path) ? [permissionFor(["fetch"]) as Reached] : ref ? reached(ref) : [];
        for (const r of more) if (!found.some((f) => f.api === r.api)) found.push(r);
      },
    });
    return found;
  };
  const reached = (ref: Ref): Reached[] => {
    if ("library" in ref) return usesOf(ref.library);
    const api = "sdk" in ref ? permissionFor(ref.sdk) : undefined;
    return api ? [api] : [];
  };

  const uses: Use[] = [];
  const assets: Asset[] = [];
  const translations: Translation[] = [];
  for (const [file, module] of modules) {
    if (module.library) continue;
    const record = (found: readonly Reached[], node: Node) => {
      for (const r of found) uses.push({ ...r, file: display(file), ...at(node.loc) });
    };
    traverse(module.ast, {
      ImportExpression({ node }) {
        if (node.source.type !== "StringLiteral") {
          findings.push({
            level: "error",
            file: display(file),
            ...at(node.loc),
            message: "import() needs a string literal, so the bundler can include the module; the sandbox has no module loader",
          });
        }
      },
      ReferencedIdentifier(path) {
        if (path.parentPath.isExportSpecifier()) return;
        if (globalFetch(path)) record([permissionFor(["fetch"]) as Reached], path.node);
        const { ref, outer } = refAt(path, module);
        if (ref) record(reached(ref), path.node);
        if (!ref || !("sdk" in ref)) return;
        const call = outer.parentPath;
        if (ref.sdk.join(".") === "t" && call.isCallExpression() && call.node.callee === outer.node) {
          const [id, args] = call.node.arguments;
          if (id?.type === "StringLiteral")
            translations.push({ id: id.value, args: argNames(args), file: display(file), ...at(call.node.loc) });
          return;
        }
        if (!outer.parentPath.isJSXOpeningElement()) return;
        const element = outer.parentPath.node as JSXOpeningElement;
        const where = { file: display(file), ...at(element.loc) };
        const component = ref.sdk.join(".");
        const problem =
          component === "Button" || component === "Menu" ? buttonProblem(component, element) : nameProblem(component, element);
        const image = component === "Image" ? imageAsset(element) : undefined;
        if (problem) findings.push({ level: "error", ...where, message: problem });
        const color = component === "Text" || component === "Icon" ? stringProp(element, "color") : undefined;
        if (typeof color === "string") {
          const background = backgroundOf(outer.parentPath.parentPath as NodePath<JSXElement>, module);
          const low = contrastProblem(color, background, component === "Text");
          if (low) findings.push({ level: "warning", ...where, message: low });
        }
        if (image && "problem" in image) findings.push({ level: "error", ...where, message: image.problem });
        else if (image) assets.push({ src: image.asset, ...where });
      },
    });
  }
  return { uses, assets, findings, translations };
}

/** The names of a `t()` call's arguments, when they are an object literal with no spread or computed key. */
function argNames(args: Node | undefined): string[] | undefined {
  if (args === undefined) return [];
  if (args.type !== "ObjectExpression") return undefined;
  const names: string[] = [];
  for (const property of args.properties) {
    if (property.type === "SpreadElement" || property.computed) return undefined;
    const key = property.key;
    if (key.type === "Identifier") names.push(key.name);
    else if (key.type === "StringLiteral") names.push(key.value);
    else return undefined;
  }
  return names;
}

const exportName = (node: { type: string; name?: string; value?: string }) =>
  (node.type === "Identifier" ? node.name : node.value) as string;

/** The names a `export <declaration>` declares (functions, classes and plain variables). */
function declaredNames(declaration: Node | null | undefined): string[] {
  if (declaration?.type === "VariableDeclaration") {
    return declaration.declarations.flatMap((d) => (d.id.type === "Identifier" ? [d.id.name] : []));
  }
  if (declaration?.type === "FunctionDeclaration" || declaration?.type === "ClassDeclaration") {
    return [(declaration.id as Identifier).name]; // only `export default` may leave it out
  }
  return [];
}

/**
 * The entry file of an installed package built on the SDK (it depends on `@notcho/sdk`), found in node_modules
 * from `dir` upwards as Node does, through its `exports` with the bundler's conditions; undefined for any other
 * package or a subpath.
 */
function packageEntry(dir: string, specifier: string, read: (path: string) => string | undefined): string | undefined {
  for (let at = dir; ; at = dirname(at)) {
    const folder = join(at, "node_modules", specifier);
    const text = read(join(folder, "package.json"));
    if (text !== undefined) {
      const pkg = parseObject(text);
      const field = (name: string) => (pkg?.[name] ?? {}) as Record<string, unknown>;
      const dependsOnSdk = SDK in field("dependencies") || SDK in field("peerDependencies");
      const exports = field("exports");
      const entry = exportTarget(typeof pkg?.exports === "string" || !("." in exports) ? pkg?.exports : exports["."]);
      return dependsOnSdk && entry !== undefined ? join(folder, entry) : undefined;
    }
    if (dirname(at) === at) return undefined;
  }
}

/** The conditions `bun build --target browser` matches in a package's `exports`. */
const CONDITIONS = new Set(["browser", "import", "default"]);

/**
 * The file an `exports` target names: a string, or the first matching condition (in the package's order) whose
 * target resolves, as Node resolves them. shortcut: arrays of fallbacks aren't read; no SDK package uses them.
 */
function exportTarget(target: unknown): string | undefined {
  if (typeof target === "string") return target;
  if (typeof target !== "object" || target === null || Array.isArray(target)) return undefined;
  for (const [condition, value] of Object.entries(target)) {
    const file = CONDITIONS.has(condition) ? exportTarget(value) : undefined;
    if (file !== undefined) return file;
  }
  return undefined;
}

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

/** The file a relative specifier names, loaded on first sight; undefined when it is missing. */
function resolveFile(dir: string, specifier: string, load: (file: string) => boolean): string | undefined {
  const base = join(dir, specifier);
  const stem = base.replace(/\.[jt]sx?$/, "");
  const candidates = [base, ...EXTENSIONS.map((e) => stem + e), ...EXTENSIONS.map((e) => join(base, `index${e}`))];
  return candidates.find(load);
}
