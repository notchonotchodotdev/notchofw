import { expect, test } from "bun:test";
import { fileURLToPath } from "node:url";
import { type Rendered, render } from "@notcho/test";

// The plugin's folder, found from this file, so the tests run from any working directory.
const plugin = fileURLToPath(new URL("..", import.meta.url));
const PAGES = ["Layout", "Content", "Controls", "Display", "Feedback", "Selection", "Widgets"];

type Tree = NonNullable<ReturnType<Rendered["getTree"]>>;
const all = (node: Tree): Tree[] => [node, ...(node.children ?? []).flatMap(all)];

/** The innermost `Pressable` holding the text `text`, to press as a click on it does. */
function pressable(rendered: Rendered, text: string) {
  const element = rendered.getByText(text);
  const holds = (node: Tree): boolean => (node.type === "Text" && node.props.value === text) || (node.children ?? []).some(holds);
  const node = all(rendered.getTree("expanded") as Tree)
    .filter((n) => n.type === "Pressable" && holds(n))
    .at(-1) as Tree;
  return { ...element, node };
}

test("every page, in both themes, is a frame the core accepts, with nothing VoiceOver can't name", async () => {
  const rendered = await render(plugin);
  await rendered.expand();
  for (const theme of ["Dark", "Custom"]) {
    await rendered.press(pressable(rendered, theme));
    for (const page of PAGES) {
      await rendered.press(pressable(rendered, page));
      expect(rendered.errors).toEqual([]);
      expect(rendered.accessibilityWarnings).toEqual([]);
    }
  }
  expect(rendered.getTree("compactLeading")).not.toBeNull();
  expect(rendered.getTree("compactTrailing")).not.toBeNull();
  await rendered.unmount();
});

test("the compact slots take the theme the panel switched to", async () => {
  const rendered = await render(plugin);
  await rendered.expand();
  expect(JSON.stringify(rendered.getTree("compactLeading"))).toContain('"color":"accent"');
  await rendered.press(pressable(rendered, "Custom"));
  // The compact slots render again once the panel has closed.
  await rendered.collapse();
  await rendered.advanceTime(1000);
  expect(JSON.stringify(rendered.getTree("compactLeading"))).toContain('"color":"#FFB547"');
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});
