import { describe, expect, it } from "vitest";
import { Text } from "../src/components.ts";
import type { Child } from "../src/element.ts";
import { format } from "../src/format.ts";
import { format as fromIndex } from "../src/index.ts";
import { Root } from "../src/reconciler.ts";

// No host is loaded here: the helpers only build props, and the host formats them when it draws.
const render = (child: Child) =>
  new Root(
    () => child,
    () => "h",
  ).render();

describe("format helpers build host-formatted Text props (§10.5)", () => {
  it("is exported from the SDK", () => {
    expect(fromIndex).toBe(format);
  });

  it("formats a number, with Intl-style options", () => {
    expect(format.number(1234.5)).toEqual({ number: { value: 1234.5 } });
    expect(format.number(0.25, { style: "currency", currency: "EUR", maximumFractionDigits: 2, notation: "compact" })).toEqual({
      number: { value: 0.25, style: "currency", currency: "EUR", maximumFractionDigits: 2, notation: "compact" },
    });
  });

  it("keeps very large and tiny numbers exactly", () => {
    for (const value of [1e21, -1e300, Number.MAX_VALUE, Number.MIN_VALUE, -0]) {
      expect(format.number(value)).toEqual({ number: { value } });
    }
  });

  it("refuses a number JSON can't carry", () => {
    for (const value of [Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY]) {
      expect(() => format.number(value)).toThrow(new RangeError(`format.number needs a finite number; got ${value}.`));
    }
  });

  it("formats a date from a Date or epoch milliseconds", () => {
    expect(format.date(new Date(0))).toEqual({ date: { value: 0 } });
    expect(format.date(1_700_000_000_000.9, { dateStyle: "full", timeStyle: "short" })).toEqual({
      date: { value: 1_700_000_000_000, dateStyle: "full", timeStyle: "short" },
    });
    expect(format.date(8.64e15)).toEqual({ date: { value: 8.64e15 } });
  });

  it("refuses an invalid date", () => {
    for (const date of [new Date("not a date"), Number.NaN, 8.64e15 + 1, -8.64e15 - 1]) {
      expect(() => format.date(date)).toThrow(new RangeError("format.date got an invalid date."));
    }
  });

  it("formats a relative time", () => {
    expect(format.relative(-3, "day")).toEqual({ relative: { value: -3, unit: "day" } });
    expect(() => format.relative(Number.NaN, "hour")).toThrow(new RangeError("format.relative needs a finite number; got NaN."));
    expect(format.relative(-1e12, "second")).toEqual({ relative: { value: -1e12, unit: "second" } });
    expect(format.relative(1e12, "second")).toEqual({ relative: { value: 1e12, unit: "second" } });
    const far = new RangeError("format.relative needs at most 1e12 units either way; got 1000000000001.");
    expect(() => format.relative(1e12 + 1, "second")).toThrow(far);
    expect(() => format.relative(-1e12 - 1, "second")).toThrow(RangeError);
  });

  it("renders a Text the host formats, with no text of its own", () => {
    expect(render(<Text format={format.number(1234.5)} style="caption" />)).toEqual({
      type: "Text",
      props: { format: { number: { value: 1234.5 } }, style: "caption" },
    });
  });

  it("rejects a formatted Text with children", () => {
    expect(() => render(<Text format={format.number(1)}>{"x" as never}</Text>)).toThrow(
      "<Text> takes its text as value, children or format: only one.",
    );
  });

  it("types the props", () => {
    void (<Text format={format.relative(1, "week")} weight="bold" />);
    // @ts-expect-error value or format, not both
    void (<Text value="a" format={format.number(1)} />);
    // @ts-expect-error a format is built by the helpers' shape
    void (<Text format={{ number: { value: "1" } }} />);
    // @ts-expect-error relative needs a unit
    void format.relative(1);
    // @ts-expect-error the currency style needs a currency code
    void format.number(1, { style: "currency", currency: 3 });
  });
});
