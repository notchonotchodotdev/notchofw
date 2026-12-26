import { describe, expect, it } from "vitest";
import { argumentsOf, formatMessage, parseMessage } from "../src/messages.ts";

const english = (_locale: string, n: number) => (n === 1 ? "one" : "other");
const format = (message: string, args: Record<string, string | number> = {}) =>
  formatMessage(parseMessage(message), args, (n) => english("en", n));

describe("messages: ICU-lite (spec §11.2)", () => {
  it("puts named arguments in, and leaves text and stray characters as they are", () => {
    expect(format("Hello, {name}!", { name: "Ada" })).toBe("Hello, Ada!");
    expect(format("{a}{b} and {a}", { a: 1, b: "x" })).toBe("1x and 1");
    expect(format("100% # done")).toBe("100% # done");
    expect(format("")).toBe("");
  });

  it("keeps an argument it wasn't given as written", () => {
    expect(format("Hi {name}")).toBe("Hi {name}");
    // Only the arguments' own names count, not ones every object inherits.
    expect(format("{toString} {constructor} {__proto__}")).toBe("{toString} {constructor} {__proto__}");
  });

  it("picks a plural branch by an exact value, then the host's category, then other", () => {
    const files = "{count, plural, =0 {No files} one {# file} other {# files}}";
    expect(format(files, { count: 0 })).toBe("No files");
    expect(format(files, { count: 1 })).toBe("1 file");
    expect(format(files, { count: 7 })).toBe("7 files");
    expect(format("{n, plural, one {# x} other {# xs}}", { n: "1" })).toBe("1 x");
    expect(format("{n,plural,few{few}other{many of {who}}}", { n: 3, who: "us" })).toBe("many of us");
    expect(format("{n, plural, other {# x}}", { n: 1 }), "no branch for its category").toBe("1 x");
  });

  it("nests plurals, # being the innermost one's number", () => {
    const message = "{a, plural, other {{b, plural, one {# b} other {# bs}} of #}}";
    expect(format(message, { a: 5, b: 1 })).toBe("1 b of 5");
  });

  it("refuses a message it can't read, saying where", () => {
    for (const [message, why] of [
      ["Hello {", "at 7: an argument name such as count"],
      ["Hello }", "at 6: a `}` without its `{`"],
      ["{1x}", "at 1: an argument name such as count"],
      ["{n, select, a {b}}", "at 4: only plural is supported"],
      ["{n, plural, one {x}}", "at 0: a plural needs an `other` branch"],
      ["{n, plural, lots {x} other {y}}", "at 12: a plural branch is =<number>, zero, one, two, few, many or other"],
      ["{n, plural, other x}", "at 18: a branch's message goes in { }"],
      ["{n plural}", "at 3: a `{` without its `}`"],
      ["{n, plural, other {x}", "at 21: a `{` without its `}`"],
    ] as const) {
      expect(() => parseMessage(message), message).toThrow(new SyntaxError(why));
    }
  });

  it("lists the arguments a message uses, plurals' included", () => {
    expect(argumentsOf(parseMessage("{a} {n, plural, one {{b}} other {#}} {a}"))).toEqual(["a", "n", "b"]);
    expect(argumentsOf(parseMessage("plain"))).toEqual([]);
  });
});
