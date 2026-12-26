// ICU-lite messages for plugins' catalogs (spec §11.2, ADR 0028): text, `{name}` arguments and
// `{name, plural, =0 {…} one {…} other {…}}`, `#` being the plural's number. The host gives the
// plural category, since the sandbox has no `Intl`.
// shortcut: no quoting, so a message can't show `{` or `}`; add ICU's apostrophes if one must.

/** One piece of a parsed message. */
export type Part = string | { arg: string } | { arg: string; plural: Record<string, Part[]> } | { number: true };

/** A message's named arguments. */
export type MessageArgs = Record<string, string | number>;

const NAME = /[A-Za-z_][A-Za-z0-9_]*/y;
const SELECTOR = /=\d+|zero|one|two|few|many|other/y;
const SPACE = /\s*/y;

/** `message` as parts; a SyntaxError says what is wrong and at which character. */
export function parseMessage(message: string): Part[] {
  let at = 0;
  const fail = (why: string, where = at): never => {
    throw new SyntaxError(`at ${where}: ${why}`);
  };
  const match = (pattern: RegExp) => {
    pattern.lastIndex = at;
    const found = pattern.exec(message)?.[0];
    if (found !== undefined) at += found.length;
    return found;
  };
  const expect = (char: string, why: string) => {
    match(SPACE);
    if (message[at] !== char) fail(why);
    at += 1;
  };
  /** Text and arguments up to a `}`, which only a branch (`inPlural`) may end at. */
  const parts = (inPlural: boolean): Part[] => {
    const out: Part[] = [];
    let text = "";
    while (at < message.length && message[at] !== "}") {
      const char = message[at] as string;
      if (char === "{") {
        if (text) out.push(text);
        text = "";
        out.push(argument());
      } else if (char === "#" && inPlural) {
        if (text) out.push(text);
        text = "";
        out.push({ number: true });
        at += 1;
      } else {
        text += char;
        at += 1;
      }
    }
    if (text) out.push(text);
    if (!inPlural && at < message.length) fail("a `}` without its `{`");
    return out;
  };
  const argument = (): Part => {
    const opened = at;
    at += 1;
    match(SPACE);
    const arg = match(NAME) ?? fail("an argument name such as count");
    match(SPACE);
    if (message[at] !== ",") {
      expect("}", "a `{` without its `}`");
      return { arg };
    }
    at += 1;
    match(SPACE);
    const kind = at;
    if (match(NAME) !== "plural") fail("only plural is supported", kind);
    expect(",", "a `{` without its `}`");
    const plural: Record<string, Part[]> = {};
    for (match(SPACE); at < message.length && message[at] !== "}"; match(SPACE)) {
      const selector = match(SELECTOR) ?? fail("a plural branch is =<number>, zero, one, two, few, many or other");
      expect("{", "a branch's message goes in { }");
      plural[selector] = parts(true);
      expect("}", "a `{` without its `}`");
    }
    expect("}", "a `{` without its `}`");
    if (plural.other === undefined) fail("a plural needs an `other` branch", opened);
    return { arg, plural };
  };
  return parts(false);
}

/** `parts` with `args` put in; `category` gives a number's plural category. An argument not given stays as written. */
export function formatMessage(parts: Part[], args: MessageArgs, category: (n: number) => string, count?: number): string {
  let out = "";
  for (const part of parts) {
    if (typeof part === "string") out += part;
    else if ("number" in part) out += String(count);
    else if (!Object.hasOwn(args, part.arg)) out += `{${part.arg}}`;
    else if ("plural" in part) {
      const n = Number(args[part.arg]);
      const branch = part.plural[`=${n}`] ?? part.plural[category(n)] ?? (part.plural.other as Part[]);
      out += formatMessage(branch, args, category, n);
    } else out += String(args[part.arg]);
  }
  return out;
}

/** The arguments `parts` use, once each, in order. */
export function argumentsOf(parts: Part[]): string[] {
  const names = new Set<string>();
  const visit = (list: Part[]) => {
    for (const part of list) {
      if (typeof part === "string" || "number" in part) continue;
      names.add(part.arg);
      if ("plural" in part) for (const branch of Object.values(part.plural)) visit(branch);
    }
  };
  visit(parts);
  return [...names];
}
