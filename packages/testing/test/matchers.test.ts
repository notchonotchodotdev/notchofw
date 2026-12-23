import { describe, expect, it } from "vitest";
import { matchers } from "../src/matchers.ts";
import type { Node, RenderFrame } from "../src/protocol.ts";
import { byText, latest } from "../src/queries.ts";

expect.extend(matchers);

declare module "vitest" {
  interface Assertion {
    toContainText(text: string | RegExp): void;
    toHaveNode(node: { type: string; props?: Record<string, unknown> }): void;
  }
}

const text = (value: string): Node => ({ type: "Text", props: { value } }) as Node;
const button = (label: string): Node => ({ type: "Button", props: { label } }) as Node;
const stack = (...children: Node[]): Node => ({ type: "Stack", props: {}, children }) as Node;
const frame = (plugin: string, slots: RenderFrame["slots"]): RenderFrame => ({ seq: 1, plugin, revision: 1, slots });

const rendered = {
  frames: [
    frame("a.b.one", { expanded: stack(text("Count 0"), button("Add"), button("Remove")), compactLeading: text("0") }),
    frame("a.b.two", { compactTrailing: text("two") }),
  ],
};

const OUTLINE = `Rendered:
  a.b.one, expanded:
    Stack
      Text "Count 0"
      Button "Add"
      Button "Remove"
  a.b.one, compactLeading:
    Text "0"
  a.b.two, compactTrailing:
    Text "two"`;

describe("toContainText", () => {
  it("passes when any plugin's text or button label contains the text, or matches the pattern", () => {
    expect(rendered).toContainText("unt 0");
    expect(rendered).toContainText("Remove");
    expect(rendered).toContainText(/^tw/);
    expect(rendered).not.toContainText("Count 1");
  });

  it("looks only inside an element when given one", () => {
    const [count] = byText(latest(rendered.frames), "Count 0");
    expect(count).toContainText("Count");
    expect(count).not.toContainText("Add");
  });

  it("fails with the rendered trees, or where the text is when negated", () => {
    expect(() => expect(rendered).toContainText("Nope")).toThrow(`No text containing "Nope" is rendered.\n${OUTLINE}`);
    expect(() => expect(rendered).not.toContainText(/Count/)).toThrow(
      'Expected no text matching /Count/, but expanded > Stack[0] > Text[0] (a.b.one) shows "Count 0".',
    );
  });

  it("says when nothing is rendered", () => {
    expect(() => expect({ frames: [] }).toContainText("x")).toThrow('No text containing "x" is rendered.\nNothing is rendered.');
  });
});

describe("toHaveNode", () => {
  it("passes when a node has the type and every prop given", () => {
    expect(rendered).toHaveNode({ type: "Button", props: { label: "Remove" } });
    expect(rendered).toHaveNode({ type: "Stack" });
    expect(rendered).not.toHaveNode({ type: "Button", props: { label: "Reset" } });
    expect(rendered).not.toHaveNode({ type: "Toggle" });
  });

  it("compares props deeply", () => {
    const tree = { type: "Stack", props: { padding: { top: 4, bottom: 2 } }, children: [] } as unknown as Node;
    const withPadding = { frames: [frame("a.b.c", { expanded: tree })] };
    expect(withPadding).toHaveNode({ type: "Stack", props: { padding: { bottom: 2, top: 4 } } });
    expect(withPadding).not.toHaveNode({ type: "Stack", props: { padding: { top: 4 } } });
  });

  it("fails with a diff against the closest node of that type, then the trees", () => {
    expect(() => expect(rendered).toHaveNode({ type: "Button", props: { label: "Reset", icon: "plus" } })).toThrow(
      `No Button with {"label":"Reset","icon":"plus"} is rendered. The closest is expanded > Stack[0] > Button[1] (a.b.one):
  - label: "Reset"
  + label: "Add"
  - icon: "plus"
  + icon: undefined
${OUTLINE}`,
    );
  });

  it("diffs only the props that differ, against the node with the most of them", () => {
    expect(() => expect(rendered).toHaveNode({ type: "Button", props: { label: "Remove", icon: "plus" } })).toThrow(
      `No Button with {"label":"Remove","icon":"plus"} is rendered. The closest is expanded > Stack[0] > Button[2] (a.b.one):
  - icon: "plus"
  + icon: undefined
${OUTLINE}`,
    );
  });

  it("fails with the trees when no node has the type, and says where one is when negated", () => {
    expect(() => expect(rendered).toHaveNode({ type: "Toggle" })).toThrow(`No Toggle is rendered.\n${OUTLINE}`);
    expect(() => expect(rendered).not.toHaveNode({ type: "Text", props: { value: "two" } })).toThrow(
      'Expected no Text with {"value":"two"}, but compactTrailing > Text[0] (a.b.two) is one.',
    );
  });

  it("refuses what isn't a render or an element", () => {
    expect(() => expect(42).toHaveNode({ type: "Text" })).toThrow("toHaveNode takes what render() returned, or an element a query found.");
    expect(() => expect({}).toHaveNode({ type: "Text" })).toThrow("toHaveNode takes");
    expect(() => expect(null).toContainText("x")).toThrow("toContainText takes what render() returned, or an element a query found.");
  });
});
