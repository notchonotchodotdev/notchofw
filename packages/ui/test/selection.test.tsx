import { Button, Text, useEffect, useState } from "@notcho/sdk";
import { describe, expect, it, vi } from "vitest";
import type { Node } from "../../sdk/src/protocol.ts";
import { Checkbox, defaultTheme, Radio, RadioGroup, SegmentedControl, Stepper, Tabs, ThemeProvider } from "../src/index.ts";
import { depth, find, nodes, render, texts, warnings } from "./render.ts";

const t = defaultTheme;
const props = (node: Node | null | undefined) => node?.props as Record<string, unknown>;
const pressables = (tree: Node | null) => nodes(tree).filter((n) => n.type === "Pressable");
/** A node's height on screen: its content box plus padding on both sides (§10.6). */
const outerHeight = (node: Node | undefined) => (props(node).height as number) + 2 * ((props(node).padding as number | undefined) ?? 0);
/** Each pressable's tap target is at least 24 pt tall and wide: its first child sets its size. */
const expectTargets = (tree: Node | null) => {
  for (const pressable of pressables(tree)) {
    const box = pressable.children?.[0];
    expect(outerHeight(box)).toBeGreaterThanOrEqual(24);
    expect(props(box).minWidth ?? props(box).width).toBeGreaterThanOrEqual(24);
  }
};
const options = [
  { value: "day", label: "Day" },
  { value: "week", label: "Week" },
  { value: "month", label: "Month" },
];

describe("Checkbox", () => {
  it("is a checkbox VoiceOver reads as checked or not, and a press asks for the other state", () => {
    const onChange = vi.fn();
    const off = render(() => <Checkbox label="Done" checked={false} onChange={onChange} />);
    expect(props(off.tree)).toMatchObject({ accessibilityRole: "checkbox", accessibilityState: { checked: false }, disabled: false });
    expect(texts(off.tree)).toEqual(["Done"]);
    expect(find(off.tree, "Icon")).toBeUndefined();
    off.press(off.tree as Node);
    expect(onChange).toHaveBeenLastCalledWith(true);
    const on = render(() => <Checkbox label="Done" checked onChange={onChange} />);
    expect(props(on.tree).accessibilityState).toEqual({ checked: true });
    expect(props(find(on.tree, "Icon"))).toMatchObject({ name: "check", accessibilityHidden: true });
    on.press(on.tree as Node);
    expect(onChange).toHaveBeenLastCalledWith(false);
    expect(warnings(on.tree)).toEqual([]);
  });

  it("fills its box with the accent when checked", () => {
    const box = (checked: boolean) =>
      props(find(render(() => <Checkbox label="a" checked={checked} onChange={() => {}} />).tree, "Stack")?.children?.[0]);
    expect(box(true).background).toBe(t.colors.accent);
    expect(box(false).background).toBe(t.colors.surfaceRaised);
  });

  it("disabled, sends nothing (the host drops the press) and is announced dimmed, its label subtle", () => {
    const { tree } = render(() => <Checkbox label="Done" checked={false} onChange={() => {}} disabled />);
    expect(props(tree).disabled).toBe(true);
    expect(props(find(tree, "Text")).color).toBe(t.colors.subtle);
    expect(props(find(render(() => <Checkbox label="a" checked={false} onChange={() => {}} />).tree, "Text")).color).toBe(
      t.colors.foreground,
    );
  });

  it("has a tap target of at least 24 pt", () => {
    expectTargets(render(() => <Checkbox label="a" checked onChange={() => {}} />).tree);
  });
});

describe("RadioGroup", () => {
  const group = (value: string | undefined, onChange = vi.fn()) =>
    render(() => (
      <RadioGroup value={value} onChange={onChange}>
        <Radio value="day" label="Day" />
        <Text value="between" />
        {[<Radio key="w" value="week" label="Week" />, false]}
        <Radio value="month" label="Month" disabled />
      </RadioGroup>
    ));

  it("announces each radio as selected or not, and its position among the group's radios", () => {
    const { tree } = group("week");
    expect(pressables(tree).map(props)).toMatchObject([
      { accessibilityRole: "radio", accessibilityState: { selected: false }, accessibilityValue: "1 of 3" },
      { accessibilityRole: "radio", accessibilityState: { selected: true }, accessibilityValue: "2 of 3" },
      { accessibilityRole: "radio", accessibilityState: { selected: false }, accessibilityValue: "3 of 3" },
    ]);
    expect(texts(tree)).toEqual(["Day", "between", "Week", "Month"]);
    expect(warnings(tree)).toEqual([]);
  });

  it("marks the selected radio with a filled accent circle", () => {
    const icons = nodes(group("day").tree).filter((n) => n.type === "Icon");
    expect(icons.map(props)).toMatchObject([
      { name: "circle-filled", color: t.colors.accent, accessibilityHidden: true },
      { name: "circle", color: t.colors.muted },
      { name: "circle", color: t.colors.muted },
    ]);
  });

  it("selects none when the value is none of its radios', or undefined", () => {
    for (const value of ["year", undefined]) {
      expect(pressables(group(value).tree).map((n) => props(n).accessibilityState)).toEqual([
        { selected: false },
        { selected: false },
        { selected: false },
      ]);
    }
  });

  it("calls onChange with a pressed radio's value", () => {
    const onChange = vi.fn();
    const radios = group("day", onChange);
    radios.press(pressables(radios.tree)[1]);
    expect(onChange).toHaveBeenCalledWith("week");
  });

  it("disables a disabled radio (not pressable, announced dimmed), its label subtle", () => {
    const [day, , month] = pressables(group("day").tree);
    expect(props(day).disabled).toBe(false);
    expect(props(month).disabled).toBe(true);
    expect(props(find(month as Node, "Text")).color).toBe(t.colors.subtle);
  });

  it("gives a Radio inside another component no position, as the group counts only its own children", () => {
    const Wrapped = () => <Radio value="day" label="Day" />;
    const { tree } = render(() => (
      <RadioGroup value="day" onChange={() => {}}>
        <Wrapped />
      </RadioGroup>
    ));
    expect(props(find(tree, "Pressable"))).toMatchObject({ accessibilityState: { selected: true } });
    expect(props(find(tree, "Pressable"))).not.toHaveProperty("accessibilityValue");
  });

  it("refuses a Radio outside a RadioGroup, saying where it goes", () => {
    expect(() => render(() => <Radio value="a" label="A" />)).toThrow("A Radio must be inside a RadioGroup.");
  });

  it("has a tap target of at least 24 pt per radio", () => {
    expectTargets(group("day").tree);
  });
});

describe("SegmentedControl", () => {
  const control = (value: string | undefined, onChange = vi.fn(), disabled = false) =>
    render(() => (
      <SegmentedControl options={options.map((o, i) => (disabled && i === 2 ? { ...o, disabled } : o))} value={value} onChange={onChange} />
    ));

  it("announces each segment as selected or not, and its position, filling the selected one with the accent", () => {
    const { tree } = control("week");
    expect(pressables(tree).map(props)).toMatchObject([
      { accessibilityRole: "radio", accessibilityState: { selected: false }, accessibilityValue: "1 of 3" },
      { accessibilityRole: "radio", accessibilityState: { selected: true }, accessibilityValue: "2 of 3" },
      { accessibilityRole: "radio", accessibilityState: { selected: false }, accessibilityValue: "3 of 3" },
    ]);
    expect(pressables(tree).map((p) => props(p.children?.[0]).background)).toEqual([undefined, t.colors.accent, undefined]);
    expect(warnings(tree)).toEqual([]);
  });

  it("selects none when the value is none of its options'", () => {
    expect(pressables(control("year").tree).some((n) => (props(n).accessibilityState as { selected: boolean }).selected)).toBe(false);
  });

  it("calls onChange with a pressed segment's value", () => {
    const onChange = vi.fn();
    const segments = control("day", onChange);
    segments.press(pressables(segments.tree)[2]);
    expect(onChange).toHaveBeenCalledWith("month");
  });

  it("disables a disabled option (not pressable, announced dimmed), its label subtle", () => {
    const segments = pressables(control("day", vi.fn(), true).tree);
    expect(segments.map((s) => props(s).disabled)).toEqual([false, false, true]);
    expect(props(find(segments[2] as Node, "Text")).color).toBe(t.colors.subtle);
  });

  it("lays the segments out in a row in logical order, which the host mirrors right to left (§10.6)", () => {
    const { tree } = control("day");
    expect(props(tree).direction).toBe("row");
    expect(texts(tree)).toEqual(["Day", "Week", "Month"]);
  });

  it("has a tap target of at least 24 pt per segment", () => {
    expectTargets(control("day").tree);
  });
});

describe("Stepper", () => {
  const stepper = (value: number, rest: Partial<Parameters<typeof Stepper>[0]> = {}) => {
    const onChange = vi.fn();
    const rendered = render(() => <Stepper label="Volume" value={value} onChange={onChange} {...rest} />);
    const [minus, plus] = pressables(rendered.tree);
    return { ...rendered, onChange, minus: minus as Node, plus: plus as Node };
  };

  it("steps the value down and up by step, 1 by default, showing it between its buttons", () => {
    const s = stepper(5);
    expect(texts(s.tree)).toEqual(["Volume", "5"]);
    s.press(s.minus);
    expect(s.onChange).toHaveBeenLastCalledWith(4);
    s.press(s.plus);
    expect(s.onChange).toHaveBeenLastCalledWith(6);
    const big = stepper(5, { step: 5 });
    big.press(big.plus);
    expect(big.onChange).toHaveBeenLastCalledWith(10);
  });

  it("labels its buttons for VoiceOver with what they change, and gives them the value", () => {
    const s = stepper(5);
    expect(props(s.minus)).toMatchObject({ accessibilityRole: "button", accessibilityLabel: "Decrease Volume", accessibilityValue: "5" });
    expect(props(s.plus)).toMatchObject({ accessibilityRole: "button", accessibilityLabel: "Increase Volume", accessibilityValue: "5" });
    expect(
      nodes(s.tree)
        .filter((n) => n.type === "Icon")
        .map(props),
    ).toMatchObject([
      { name: "minus", accessibilityHidden: true },
      { name: "plus", accessibilityHidden: true },
    ]);
    expect(warnings(s.tree)).toEqual([]);
  });

  it("clamps at min and max, disabling the button there", () => {
    const low = stepper(0, { min: 0, max: 10 });
    expect([props(low.minus).disabled, props(low.plus).disabled]).toEqual([true, false]);
    expect(props(find(low.minus, "Icon")).color).toBe(t.colors.subtle);
    expect(props(find(low.plus, "Icon")).color).toBe(t.colors.foreground);
    const high = stepper(10, { min: 0, max: 10 });
    expect([props(high.minus).disabled, props(high.plus).disabled]).toEqual([false, true]);
    const near = stepper(9, { min: 0, max: 10, step: 3 });
    near.press(near.plus);
    expect(near.onChange).toHaveBeenLastCalledWith(10);
    const nearLow = stepper(1, { min: 0, max: 10, step: 3 });
    nearLow.press(nearLow.minus);
    expect(nearLow.onChange).toHaveBeenLastCalledWith(0);
  });

  it("brings a value outside min and max back in with either button", () => {
    const above = stepper(15, { min: 0, max: 10 });
    expect(props(above.plus).disabled).toBe(true);
    above.press(above.minus);
    expect(above.onChange).toHaveBeenLastCalledWith(10);
    const below = stepper(-5, { min: 0, max: 10 });
    below.press(below.plus);
    expect(below.onChange).toHaveBeenLastCalledWith(0);
  });

  it("is unbounded without min and max", () => {
    const s = stepper(-1e9);
    expect([props(s.minus).disabled, props(s.plus).disabled]).toEqual([false, false]);
    s.press(s.minus);
    expect(s.onChange).toHaveBeenLastCalledWith(-1e9 - 1);
  });

  it("rounds to the step's decimals: 0.1 + 0.2 is 0.3, and shows that many", () => {
    const s = stepper(0.2, { step: 0.1 });
    s.press(s.plus);
    expect(s.onChange).toHaveBeenLastCalledWith(0.3);
    expect(texts(stepper(0.1 + 0.2, { step: 0.1 }).tree)).toEqual(["Volume", "0.3"]);
    expect(texts(stepper(1, { step: 0.25 }).tree)).toEqual(["Volume", "1.00"]);
    const fine = stepper(0.7, { step: 0.05 });
    fine.press(fine.minus);
    expect(fine.onChange).toHaveBeenLastCalledWith(0.65);
  });

  it("has a tap target of at least 24 pt per button", () => {
    expectTargets(stepper(1).tree);
  });
});

describe("Tabs", () => {
  /** A page counting its presses, and saying when it is unmounted. */
  const Counter = ({ name, onUnmount }: { name: string; onUnmount: (name: string) => void }) => {
    const [count, setCount] = useState(0);
    useEffect(() => () => onUnmount(name), []);
    return [<Text key="t" value={`${name} ${count}`} />, <Button key="b" label="Add" onPress={() => setCount((c) => c + 1)} />];
  };
  const tabs = (initial: string | undefined) => {
    const onUnmount = vi.fn();
    let select: (value: string) => void = () => {};
    const rendered = render(() => {
      const [value, setValue] = useState(initial);
      select = setValue;
      return (
        <Tabs
          value={value}
          onChange={setValue}
          pages={[
            { value: "today", label: "Today", content: <Counter name="today" onUnmount={onUnmount} /> },
            { value: "week", label: "Week", content: <Counter name="week" onUnmount={onUnmount} /> },
            { value: "month", label: "Month", content: <Counter name="month" onUnmount={onUnmount} />, disabled: true },
          ]}
        />
      );
    });
    // Object.assign keeps `tree` a getter, so it shows the latest render.
    return Object.assign(rendered, {
      onUnmount,
      select: (value: string) => {
        select(value);
        rendered.rerender();
      },
    });
  };

  it("announces each tab as selected or not, and its position, above the selected page only", () => {
    const { tree } = tabs("week");
    expect(pressables(tree).map(props)).toMatchObject([
      { accessibilityRole: "tab", accessibilityState: { selected: false }, accessibilityValue: "1 of 3" },
      { accessibilityRole: "tab", accessibilityState: { selected: true }, accessibilityValue: "2 of 3" },
      { accessibilityRole: "tab", accessibilityState: { selected: false }, accessibilityValue: "3 of 3" },
    ]);
    expect(texts(tree)).toEqual(["Today", "Week", "Month", "week 0"]);
    expect(pressables(tree).map((p) => props(find(p, "Text")).color)).toEqual([t.colors.muted, t.colors.foreground, t.colors.subtle]);
    expect(pressables(tree).map((p) => props(p.children?.[0]).background)).toEqual([undefined, t.colors.surfaceRaised, undefined]);
    expect(warnings(tree)).toEqual([]);
  });

  it("selects a tab when pressed", () => {
    const view = tabs("today");
    view.press(pressables(view.tree)[1]);
    view.rerender();
    expect(texts(view.tree).at(-1)).toBe("week 0");
  });

  it("unmounts the page it leaves, so a page's own state starts again when it comes back", () => {
    const view = tabs("today");
    view.press(find(view.tree, "Button"));
    view.rerender();
    expect(texts(view.tree).at(-1)).toBe("today 1");
    view.select("week");
    expect(view.onUnmount).toHaveBeenCalledWith("today");
    expect(texts(view.tree).at(-1)).toBe("week 0");
    view.select("today");
    expect(texts(view.tree).at(-1)).toBe("today 0");
  });

  it("shows no page and selects no tab when the value is none of its pages'", () => {
    const { tree } = tabs("year");
    expect(texts(tree)).toEqual(["Today", "Week", "Month"]);
    expect(pressables(tree).some((n) => (props(n).accessibilityState as { selected: boolean }).selected)).toBe(false);
  });

  it("disables a disabled tab (not pressable, announced dimmed)", () => {
    expect(pressables(tabs("today").tree).map((p) => props(p).disabled)).toEqual([false, false, true]);
  });

  it("lays its tabs out in a row in logical order, which the host mirrors right to left (§10.6)", () => {
    expect(props(tabs("today").tree?.children?.[0]).direction).toBe("row");
  });

  it("has a tap target of at least 24 pt per tab", () => {
    expectTargets(tabs("today").tree);
  });
});

describe("selection controls", () => {
  const layout = { padding: 3, width: 90, height: 40, minWidth: 10, maxWidth: 200, grow: 1 };

  it("take the layout props on their root, over its own", () => {
    const radio = render(() => (
      <RadioGroup value="a" onChange={() => {}}>
        <Radio value="a" label="a" {...layout} />
      </RadioGroup>
    ));
    expect(props(radio.tree?.children?.[0])).toMatchObject(layout);
    const roots = [
      render(() => <Checkbox label="a" checked onChange={() => {}} {...layout} />),
      render(() => <RadioGroup value="a" onChange={() => {}} {...layout} />),
      render(() => <SegmentedControl options={options} value="day" onChange={() => {}} {...layout} />),
      render(() => <Stepper label="a" value={1} onChange={() => {}} {...layout} />),
      render(() => <Tabs pages={[]} value="a" onChange={() => {}} {...layout} />),
    ];
    for (const { tree } of roots) expect(props(tree)).toMatchObject(layout);
  });

  it("read the nearest theme", () => {
    const { tree } = render(() => (
      <ThemeProvider theme={{ colors: { accent: "purple" } }}>
        <SegmentedControl options={options} value="day" onChange={() => {}} />
      </ThemeProvider>
    ));
    expect(props(find(tree, "Pressable")?.children?.[0]).background).toBe("purple");
  });

  it("at their largest (20 options each) stay far within the §10.2 limits of 2,000 nodes and depth 32", () => {
    const long = "x".repeat(200);
    const many = Array.from({ length: 20 }, (_, i) => ({ value: `${i}`, label: long, content: <Text value={long} /> }));
    const { tree } = render(() => (
      <Tabs
        value="0"
        onChange={() => {}}
        pages={[
          {
            value: "0",
            label: long,
            content: [
              <Checkbox key="c" label={long} checked onChange={() => {}} />,
              <RadioGroup key="r" value="0" onChange={() => {}}>
                {many.map((o) => (
                  <Radio key={o.value} value={o.value} label={o.label} />
                ))}
              </RadioGroup>,
              <SegmentedControl key="s" options={many} value="0" onChange={() => {}} />,
              <Stepper key="n" label={long} value={0.5} step={0.1} min={0} max={1} onChange={() => {}} />,
            ],
          },
          ...many.slice(1),
        ]}
      />
    ));
    // Tabs 2 + 3 per tab; Checkbox 5; RadioGroup 1 + 4 per radio; SegmentedControl 1 + 3 per segment; Stepper 9.
    expect(nodes(tree as Node)).toHaveLength(2 + 60 + 5 + 81 + 61 + 9);
    expect(depth(tree as Node)).toBe(5);
    expect(warnings(tree)).toEqual([]);
  });
});
