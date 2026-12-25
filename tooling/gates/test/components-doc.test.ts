import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, it } from "vitest";

// Each component in docs/components.md shows what users see: the Mac snapshot of a render corpus case that draws it (T-1905).
const repo = fileURLToPath(new URL("../../..", import.meta.url));
const doc = join(repo, "docs/components.md");
const snapshot =
  /^\.\.\/hosts\/macos\/NotchoHostKit\/Tests\/NotchoHostKitTests\/__Snapshots__\/RenderSnapshotTests\/corpusTreeDrawsAsRecorded-name\.macos-27-2-([a-z0-9-]+)\.png$/;

type Node = { type: string; children?: Node[] };
const corpus = new Map(
  (
    JSON.parse(readFileSync(join(repo, "crates/notcho-protocol/tests/fixtures/render-corpus.json"), "utf8")) as {
      name: string;
      tree: Node;
    }[]
  ).map(({ name, tree }) => [name, tree]),
);
const draws = (node: Node, type: string): boolean => node.type === type || (node.children ?? []).some((child) => draws(child, type));

/** Each `### \`Component\`` section's images. */
const sections = [...readFileSync(doc, "utf8").matchAll(/^### `(\w+)`\n([\s\S]*?)(?=^#{1,3} |(?![\s\S]))/gm)].map(
  ([, name = "", body = ""]) => ({
    name,
    images: [...body.matchAll(/!\[[^\]]*\]\(([^)\s]+)\)/g)].map(([, src = ""]) => src),
  }),
);

it("finds a section for each of the 19 components", () => {
  expect(sections).toHaveLength(19);
});

it.each(sections)("shows $name with a recorded Mac snapshot of a corpus case that draws it", ({ name, images }) => {
  expect(images).not.toEqual([]);
  for (const src of images) {
    expect(existsSync(join(dirname(doc), src)), `${src} exists`).toBe(true);
    const [, cases = ""] = src.match(snapshot) ?? [];
    const tree = corpus.get(cases);
    expect(tree, `${src} is a corpus case's macos-27-2 snapshot`).toBeDefined();
    expect(draws(tree as Node, name), `${cases} draws ${name}`).toBe(true);
  }
});
