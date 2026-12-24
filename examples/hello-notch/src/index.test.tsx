import { expect, test } from "bun:test";
import { fileURLToPath } from "node:url";
import { render } from "@notcho/test";

// The plugin's folder, found from this file, so the tests run from any working directory.
const plugin = fileURLToPath(new URL("..", import.meta.url));

test("says hello and shows the clock when the notch opens", async () => {
  const rendered = await render(plugin);
  await rendered.expand();
  expect(() => rendered.getByText("Hello from the notch")).not.toThrow();
  // The host draws DateText itself, so the test checks the node, not its text.
  expect(JSON.stringify(rendered.getTree("expanded"))).toContain('"style":"clock"');
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});

test("pins the clock beside the notch, and unpins it", async () => {
  const rendered = await render(plugin);
  expect(rendered.getTree("compactLeading")?.props).toMatchObject({ name: "sun" });
  expect(rendered.getTree("compactTrailing")?.props).toMatchObject({ style: "clock" });
  await rendered.expand();
  await rendered.press(rendered.getByText("Pin the clock"));
  await rendered.press(rendered.getByText("Unpin the clock"));
  expect(() => rendered.getByText("Pin the clock")).not.toThrow();
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});
