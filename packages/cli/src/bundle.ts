import traverse from "@babel/traverse";
import type { Finding } from "./findings.ts";
import { ALLOWED_GLOBALS } from "./globals.ts";
import { at, parseModule } from "./parse.ts";

/**
 * Checks a built bundle for what the sandbox can't run: imports, dynamic import, and missing globals (§11.6, §13.2).
 * Also lists the globals it uses (a feature test with `typeof` isn't a use), its npm packages' included.
 */
export function checkBundle(code: string, file: string): { findings: Finding[]; globals: ReadonlySet<string> } {
  const globals = new Set<string>();
  const ast = parseModule(code, file);
  if (!("program" in ast)) return { findings: [ast], globals };
  const findings: Finding[] = [];
  const error = (node: { loc?: Parameters<typeof at>[0] }, message: string) =>
    void findings.push({ level: "error", file, ...at(node.loc), message });
  const reported = new Set<string>();
  const importOf = (node: { source?: { value: string } | null; loc?: Parameters<typeof at>[0] }) => {
    if (node.source)
      error(node, `import of "${node.source.value}": a bundle is one file with no imports, since the sandbox has no module loader`);
  };

  traverse(ast, {
    ImportDeclaration: ({ node }) => importOf(node),
    ExportAllDeclaration: ({ node }) => importOf(node),
    ExportNamedDeclaration: ({ node }) => importOf(node),
    ImportExpression: ({ node }) => error(node, "dynamic import() is not available in the sandbox"),
    MetaProperty({ node }) {
      if (node.meta.name === "import") error(node, "import.meta is not available in the sandbox");
    },
    ReferencedIdentifier(path) {
      const { name } = path.node;
      if (path.scope.getBinding(name) || name === "arguments" || path.parentPath.isUnaryExpression({ operator: "typeof" })) return;
      globals.add(name);
      if (
        name === "Function" &&
        (path.parentPath.isCallExpression({ callee: path.node }) || path.parentPath.isNewExpression({ callee: path.node }))
      ) {
        error(path.node, "the Function constructor can't compile code in the sandbox");
      } else if (!ALLOWED_GLOBALS.has(name) && !reported.has(name)) {
        reported.add(name);
        error(path.node, `\`${name}\` is not available in the sandbox (spec §11.6)`);
      }
    },
  });
  return { findings, globals };
}
