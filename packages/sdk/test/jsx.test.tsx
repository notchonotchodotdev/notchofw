import { jsxDEV } from "@notcho/sdk/jsx-dev-runtime";
import { Fragment, jsx, jsxs } from "@notcho/sdk/jsx-runtime";
import { describe, expect, it } from "vitest";
import { Button, Icon, Pressable, Stack, Text } from "../src/components.ts";
import type { Child } from "../src/element.ts";
import { Root } from "../src/reconciler.ts";

const seen = new Map<unknown, string>();
const ids = (fn: unknown) => {
  if (!seen.has(fn)) seen.set(fn, `h${seen.size + 1}`);
  return seen.get(fn) as string;
};
const render = (child: Child) =>
  new Root(function Slot() {
    return child;
  }, ids).render();

describe("jsx", () => {
  it("builds an element with the key as a string", () => {
    expect(jsx("Stack", { spacing: 2 })).toEqual({ type: "Stack", props: { spacing: 2 } });
    expect(jsx("Stack", {}, 7)).toEqual({ type: "Stack", props: {}, key: "7" });
    expect(jsxs).toBe(jsx);
    expect(jsxDEV).toBe(jsx);
  });
});

describe("rendering a slot", () => {
  it("turns a tree of built-in components into the §10.1 tree", () => {
    const tree = (
      <Stack direction="row" spacing={4}>
        <Icon name="timer" key="icon" />
        <Text value="Focus" style="headline" />
      </Stack>
    );
    expect(render(tree)).toEqual({
      type: "Stack",
      props: { direction: "row", spacing: 4 },
      children: [
        { type: "Icon", key: "icon", props: { name: "timer" } },
        { type: "Text", props: { value: "Focus", style: "headline" } },
      ],
    });
  });

  it("leaves out undefined props and an empty children list", () => {
    expect(render(jsx(Stack, { spacing: undefined, children: [] }))).toStrictEqual({ type: "Stack", props: {} });
  });

  it("moves function props into handlers, by id", () => {
    const press = () => {};
    expect(render(<Button label="Go" onPress={press} />)).toEqual({
      type: "Button",
      props: { label: "Go" },
      handlers: { onPress: ids(press) },
    });
  });

  it("a Pressable is a container with its onPress in handlers", () => {
    const press = () => {};
    expect(
      render(
        <Pressable disabled accessibilityLabel="Focus" onPress={press}>
          <Text value="Focus" />
        </Pressable>,
      ),
    ).toEqual({
      type: "Pressable",
      props: { disabled: true, accessibilityLabel: "Focus" },
      handlers: { onPress: ids(press) },
      children: [{ type: "Text", props: { value: "Focus" } }],
    });
  });

  it("drops null, undefined, false and true children", () => {
    expect(
      render(
        <Stack>
          {null}
          {undefined}
          {false}
          {true}
          <Text value="a" />
        </Stack>,
      )?.children,
    ).toEqual([{ type: "Text", props: { value: "a" } }]);
  });

  it("flattens nested arrays of children", () => {
    const tree = <Stack>{[[<Text key="a" value="a" />], [[<Text key="b" value="b" />]]]}</Stack>;
    expect(render(tree)?.children?.map((n) => n.key)).toEqual(["a", "b"]);
  });

  it("uses string children of Text as its value, joined", () => {
    const name = "Ada";
    expect(render(<Text>Hello {name}</Text>)).toEqual({ type: "Text", props: { value: "Hello Ada" } });
    expect(render(<Text>{null}</Text>)).toEqual({ type: "Text", props: {} });
  });

  // Calls through `jsx` bypass the prop types, as untyped JavaScript plugins do.
  it("rejects a number as a child of Text with a hint", () => {
    expect(() => render(jsx(Text, { children: 5 }))).toThrow(
      "<Text> got the number 5 as a child. Write {String(5)}, or use format={format.number(5)}.",
    );
  });

  it("rejects Text with both a value and children", () => {
    expect(() => render(jsx(Text, { value: "a", children: "b" }))).toThrow("<Text> takes its text as value, children or format: only one.");
  });

  it("rejects an element inside Text", () => {
    expect(() => render(jsx(Text, { children: <Icon name="x" /> }))).toThrow(
      "<Text> takes only text, but got <Icon>. Put them side by side in a <Stack>.",
    );
    const Label = () => <Icon name="x" />;
    expect(() => render(jsx(Text, { children: <Label /> }))).toThrow("but got <Label>");
  });

  it("rejects text outside Text", () => {
    expect(() => render(<Stack>hi</Stack>)).toThrow('The text "hi" in <Stack> must be inside <Text>, e.g. <Text>hi</Text>.');
    expect(() => render(<Stack>{3}</Stack>)).toThrow("The text 3 in <Stack> must be inside <Text>");
    expect(() => render("hi")).toThrow("in <Slot> must be inside <Text>");
  });

  it("names the plugin component that returned stray text", () => {
    function Label() {
      return "hi";
    }
    expect(() => render(<Label />)).toThrow("in <Label> must be inside <Text>");
    expect(() => render(jsx(() => "x", {}))).toThrow("in <component> must be inside <Text>");
  });

  it("expands plugin components with their props", () => {
    const Greeting = ({ name }: { name: string }) => <Text value={`Hi ${name}`} />;
    expect(render(<Greeting name="Ada" />)).toEqual({ type: "Text", props: { value: "Hi Ada" } });
  });

  it("flattens fragments, keyed or not, into the parent", () => {
    const tree = (
      <Stack>
        <>
          <Text value="a" />
        </>
        <Fragment key="f">
          <Text value="b" />
          <Text value="c" />
        </Fragment>
      </Stack>
    );
    expect(render(tree)?.children?.map((n) => (n.type === "Text" ? n.props.value : ""))).toEqual(["a", "b", "c"]);
    expect(render(tree)?.children?.every((n) => n.key === undefined)).toBe(true);
  });

  it("renders an empty slot as null", () => {
    expect(render(null)).toBeNull();
    expect(render(<></>)).toBeNull();
  });

  it("accepts a fragment root with one child", () => {
    expect(
      render(
        <>
          <Text value="a" />
        </>,
      ),
    ).toEqual({ type: "Text", props: { value: "a" } });
  });

  it("rejects a slot with more than one root", () => {
    expect(() =>
      render(
        <>
          <Text value="a" />
          <Text value="b" />
        </>,
      ),
    ).toThrow("A slot renders one root element, but got 2. Wrap them in a <Stack>.");
  });
});
