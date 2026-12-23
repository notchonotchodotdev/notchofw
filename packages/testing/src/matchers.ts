import { isDeepStrictEqual } from "node:util";
import type { Alert } from "./connection.ts";
import type { Node, RenderFrame } from "./protocol.ts";
import { describe, type Element, latest, roots, textOf, within } from "./queries.ts";

/** What a node must be for `toHaveNode`: its type, and the props it must have (compared deeply). */
export interface NodeMatch {
  type: string;
  props?: Record<string, unknown>;
}

/** What an alert must be for `toHaveAlerted`: from this plugin, for this duration (`null`: the default). */
export interface AlertMatch {
  plugin?: string;
  duration?: number | null;
}

/** The matchers' signatures, to add to your runner's `Matchers` (Bun) or `Assertion` (Vitest) interface. */
export interface NotchoMatchers<R = unknown> {
  /** Some text or button label in the trees (or under the element) contains `text`, or matches it. */
  toContainText(text: string | RegExp): R;
  /** Some node in the trees (or under the element) has `type` and every prop given. */
  toHaveNode(node: NodeMatch): R;
  /** Some plugin asked to alert (`notch.expand`), shown or not, matching what is given. Takes what `render()` returned. */
  toHaveAlerted(alert?: AlertMatch): R;
}

interface MatcherResult {
  pass: boolean;
  message: () => string;
}

/** Jest-style matchers, for `expect.extend(matchers)` in `bun test` or Vitest. Each takes what `render()` returned or an element a query found. */
export const matchers = {
  toContainText(received: unknown, text: string | RegExp): MatcherResult {
    const found = elementsOf(received, "toContainText");
    const shows = (node: Node) => {
      const value = textOf(node);
      return typeof value === "string" && (typeof text === "string" ? value.includes(text) : text.test(value));
    };
    const match = found.find((e) => shows(e.node));
    const wanted = typeof text === "string" ? `containing ${JSON.stringify(text)}` : `matching ${text}`;
    return {
      pass: match !== undefined,
      message: () =>
        match
          ? `Expected no text ${wanted}, but ${where(match)} shows ${JSON.stringify(textOf(match.node))}.`
          : `No text ${wanted} is rendered.\n${outline(found)}`,
    };
  },

  toHaveNode(received: unknown, expected: NodeMatch): MatcherResult {
    const found = elementsOf(received, "toHaveNode");
    const wanted = Object.entries(expected.props ?? {});
    const same = (node: Node, [key, value]: [string, unknown]) => isDeepStrictEqual(props(node)[key], value);
    const ofType = found.filter((e) => e.node.type === expected.type);
    const match = ofType.find((e) => wanted.every((prop) => same(e.node, prop)));
    const what = wanted.length === 0 ? expected.type : `${expected.type} with ${JSON.stringify(expected.props)}`;
    return {
      pass: match !== undefined,
      message: () => {
        if (match) return `Expected no ${what}, but ${where(match)} is one.`;
        // The closest is the node of that type with the most of the props; the first on a tie.
        const score = (e: Element) => wanted.filter((prop) => same(e.node, prop)).length;
        const closest = ofType.reduce<Element | undefined>((best, e) => (best && score(best) >= score(e) ? best : e), undefined);
        if (!closest) return `No ${what} is rendered.\n${outline(found)}`;
        const diff = wanted
          .filter((prop) => !same(closest.node, prop))
          .flatMap(([key, value]) => [`  - ${key}: ${JSON.stringify(value)}`, `  + ${key}: ${JSON.stringify(props(closest.node)[key])}`]);
        return `No ${what} is rendered. The closest is ${where(closest)}:\n${diff.join("\n")}\n${outline(found)}`;
      },
    };
  },

  toHaveAlerted(received: unknown, expected: AlertMatch = {}): MatcherResult {
    if (typeof received !== "object" || received === null || !("alerts" in received)) {
      throw new TypeError("toHaveAlerted takes what render() returned.");
    }
    const alerts = received.alerts as Alert[];
    const { plugin, duration } = expected;
    const match = alerts.find((a) => (plugin === undefined || a.plugin === plugin) && (duration === undefined || a.duration === duration));
    const from = plugin === undefined ? "" : ` from ${plugin}`;
    const what = `alert${from}${duration === undefined ? "" : ` of ${lasting(duration)}`}`;
    const asked =
      alerts.length === 0
        ? "No plugin asked to alert."
        : `Alerts asked for:\n${alerts.map((a) => `  ${a.plugin}, ${lasting(a.duration)}`).join("\n")}`;
    return {
      pass: match !== undefined,
      message: () =>
        match
          ? `Expected no ${what}, but ${match.plugin} asked for one (${lasting(match.duration)}).`
          : `No ${what} was asked for.\n${asked}`,
    };
  },
};

const lasting = (duration: number | null) => (duration === null ? "the default duration" : `${duration} ms`);

const props = (node: Node) => node.props as Record<string, unknown>;

const where = (element: Element) => `${element.path} (${element.plugin})`;

/** Every element of a render's current trees, or under an element. */
function elementsOf(received: unknown, matcher: string): Element[] {
  if (typeof received === "object" && received !== null) {
    if ("frames" in received) return within(roots(latest(received.frames as RenderFrame[])));
    if ("node" in received) return within([received as Element]);
  }
  throw new TypeError(`${matcher} takes what render() returned, or an element a query found.`);
}

/** The trees the elements make up, one node per line, indented by depth. */
function outline(found: readonly Element[]): string {
  if (found.length === 0) return "Nothing is rendered.";
  const lines = found.map((e) => {
    const depth = e.path.split(" > ").length - 2;
    const line = `${"  ".repeat(depth + 2)}${describe(e.node)}`;
    return depth === 0 ? `  ${e.plugin}, ${e.slot}:\n${line}` : line;
  });
  return `Rendered:\n${lines.join("\n")}`;
}
