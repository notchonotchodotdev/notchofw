/** A template: what its manifest adds, what its README says it is, and its source files. */
export interface Template {
  /** Ends the README's "A notcho plugin …" sentence: what the plugin shows. */
  about: string;
  /** Manifest fields beyond the common ones; `permissions` lists what the code uses. */
  manifest: { permissions: string[]; network?: { hosts: string[] } };
  /** Project-relative path → contents; `locales/en.json` holds the text it shows, which `t()` reads. */
  files: Record<string, string>;
}

/** A catalog's JSON text, as `notcho format` writes it. */
const catalog = (messages: Record<string, string>) => `${JSON.stringify(messages, null, 2)}\n`;

// The tests find the plugin from their own file, so they run from any working directory.
const testHeader = (imports = "render") => `import { expect, test } from "bun:test";
import { fileURLToPath } from "node:url";
import { ${imports} } from "@notcho/test";

const plugin = fileURLToPath(new URL("..", import.meta.url));
`;

const minimal: Template = {
  about: 'that says hello: a sun and "Hi" beside the notch, and a greeting in the panel it opens into.',
  manifest: { permissions: [] },
  files: {
    "src/index.tsx": `import { definePlugin, Icon, notch, Text, t } from "@notcho/sdk";

export default definePlugin({
  // Beside the notch, left and right of it. The text is in locales/en.json: add a catalog to translate it.
  compact: { leading: () => <Icon name="sun" color="yellow" />, trailing: () => <Text value={t("hi")} /> },
  // The panel the notch opens into.
  expanded: () => <Text value={t("hello")} />,
  // Only an active plugin shows beside the notch.
  onLoad: () => void notch.setActive(true),
});
`,
    "src/index.test.tsx": `${testHeader()}
test("says hi beside the notch, and hello in the panel", async () => {
  const rendered = await render(plugin);
  expect(rendered.getTree("compactLeading")).toMatchObject({ type: "Icon", props: { name: "sun" } });
  expect(rendered.getTree("compactTrailing")).toMatchObject({ type: "Text", props: { value: "Hi" } });
  await rendered.expand();
  expect(rendered).toContainText("Hello from the notch");
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});
`,
    "locales/en.json": catalog({ hi: "Hi", hello: "Hello from the notch" }),
  },
};

const timer: Template = {
  about:
    "that counts down 25 minutes, beside the notch and in its panel, with Start, Pause and Reset. It keeps the time it ends at, not a count of ticks, so it stays right across sleep and clock changes.",
  manifest: { permissions: [] },
  files: {
    "src/index.tsx": `import { Button, DateText, definePlugin, Icon, notch, Stack, store, Text, t, useStore } from "@notcho/sdk";

const LENGTH = 25 * 60_000;

/** Running: the wall-clock time it ends (epoch ms). Stopped: the ms left. */
interface Timer {
  endsAt: number | null;
  left: number;
}
const IDLE: Timer = { endsAt: null, left: LENGTH };
// A store, not useState: the compact and expanded slots are separate components, and both read it.
const timer = store(IDLE);

const pad = (n: number) => String(n).padStart(2, "0");

/** \`mm:ss\`, rounded up, so it reads 25:00 until it starts. */
function format(ms: number) {
  const seconds = Math.ceil(ms / 1000);
  return \`\${pad(Math.floor(seconds / 60))}:\${pad(seconds % 60)}\`;
}

let check: number | undefined;

/** Sets the timer. While it runs, the wall clock is read at least each second, so it ends on time if the clock moves. */
function set(next: Timer) {
  clearTimeout(check);
  timer.set(next);
  if (next.endsAt !== null) check = setTimeout(finishIfDue, Math.min(next.endsAt - Date.now(), 1000));
}

function finishIfDue() {
  const current = timer.get();
  set(current.endsAt !== null && Date.now() >= current.endsAt ? IDLE : current);
}

function startOrPause() {
  const { endsAt, left } = timer.get();
  const now = Date.now();
  if (endsAt === null) set({ endsAt: now + left, left });
  else set(endsAt > now ? { endsAt: null, left: endsAt - now } : IDLE);
}

function Countdown({ size }: { size: "body" | "largeTitle" }) {
  const { endsAt, left } = useStore(timer);
  // The host counts a DateText down itself: no re-render each second, and it keeps counting while the plugin sleeps.
  if (endsAt !== null) return <DateText date={endsAt} style="timer" countsDown textStyle={size} />;
  return <Text style={size} tabularDigits value={format(left)} />;
}

function Expanded() {
  const { endsAt } = useStore(timer);
  return (
    <Stack spacing={8} padding={16}>
      <Countdown size="largeTitle" />
      <Stack direction="row" spacing={8}>
        <Button label={t(endsAt === null ? "start" : "pause")} variant="primary" onPress={startOrPause} />
        <Button label={t("reset")} variant="plain" onPress={() => set(IDLE)} />
      </Stack>
    </Stack>
  );
}

export default definePlugin({
  compact: { leading: () => <Icon name="timer" color="orange" />, trailing: () => <Countdown size="body" /> },
  expanded: Expanded,
  onLoad() {
    // Beside the notch only while running or paused; idle, the plugin gives the notch back.
    timer.subscribe((current) => void notch.setActive(current !== IDLE));
  },
});
`,
    "src/index.test.tsx": `${testHeader("type Rendered, render")}
const MINUTE = 60_000;
// A render a timer sets off arrives in a 0 ms timer, which the sandbox clamps to 4 ms.
const RENDER_MS = 4;
// The clock starts at 0, so a timer started at once ends at 25 minutes.
const ENDS_AT = 25 * MINUTE;

async function started() {
  const rendered = await render(plugin);
  await rendered.expand();
  await rendered.press(rendered.getByText("Start"));
  return rendered;
}

/** Running, the panel offers Pause; stopped, Start and the time left. */
function expectRunning(rendered: Rendered, running: boolean) {
  expect(rendered).toContainText(running ? "Pause" : "Start");
  if (!running) expect(rendered).toContainText("25:00");
}

async function done(rendered: Rendered) {
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
}

test("counts down beside the notch while it runs", async () => {
  const rendered = await started();
  await rendered.collapse();
  expect(rendered.getTree("compactLeading")).toMatchObject({ type: "Icon", props: { name: "timer" } });
  // The host draws a DateText's countdown, so the test checks the time it counts down to.
  expect(rendered.getTree("compactTrailing")).toMatchObject({ type: "DateText", props: { date: ENDS_AT } });
  await done(rendered);
});

test("counts down in the panel, pauses and resets", async () => {
  const rendered = await started();
  expect(rendered).toHaveNode({ type: "DateText", props: { date: ENDS_AT, style: "timer", countsDown: true } });
  await rendered.advanceTime(5 * MINUTE);
  await rendered.press(rendered.getByText("Pause"));
  expect(rendered).toContainText("20:00");
  await rendered.press(rendered.getByText("Reset"));
  expectRunning(rendered, false);
  await done(rendered);
});

test("ends on time", async () => {
  const rendered = await started();
  await rendered.advanceTime(ENDS_AT - 1);
  expectRunning(rendered, true);
  await rendered.advanceTime(1 + RENDER_MS);
  expectRunning(rendered, false);
  await done(rendered);
});

/** The Mac sleeps for \`ms\`; on wake the user opens the notch again. */
async function sleepFor(rendered: Rendered, ms: number) {
  await rendered.sleep();
  await rendered.advanceTime(ms);
  await rendered.wake();
  await rendered.expand();
  await rendered.advanceTime(RENDER_MS);
}

test("keeps its end across sleep, and ends on wake when asleep across it", async () => {
  const rendered = await started();
  await sleepFor(rendered, 10 * MINUTE);
  expect(rendered).toHaveNode({ type: "DateText", props: { date: ENDS_AT } });
  await sleepFor(rendered, 60 * MINUTE);
  expectRunning(rendered, false);
  await done(rendered);
});

test("the clock moving forward past its end ends it within a second", async () => {
  const rendered = await started();
  await rendered.advanceTime(10 * MINUTE);
  await rendered.setClock(new Date(60 * MINUTE));
  await rendered.advanceTime(1000 + RENDER_MS);
  expectRunning(rendered, false);
  await done(rendered);
});

test("the clock moving back keeps the end it counts down to", async () => {
  const rendered = await started();
  await rendered.advanceTime(10 * MINUTE);
  await rendered.setClock(new Date(0));
  await rendered.advanceTime(ENDS_AT - 1);
  expect(rendered).toHaveNode({ type: "DateText", props: { date: ENDS_AT } });
  await rendered.advanceTime(1 + RENDER_MS);
  expectRunning(rendered, false);
  await done(rendered);
});
`,
    "locales/en.json": catalog({ start: "Start", pause: "Pause", reset: "Reset" }),
  },
};

const networkWidget: Template = {
  about: "that fetches a quote from a server when you press Refresh, and shows it in its panel and beside the notch.",
  manifest: { permissions: ["network"], network: { hosts: ["api.example.com"] } },
  files: {
    "src/index.tsx": `import { Button, definePlugin, Icon, notch, Stack, store, Text, t, useStore } from "@notcho/sdk";

// Every host the plugin fetches from is listed in notcho.json's network.hosts.
const QUOTE_URL = "https://api.example.com/quote";

/** The quote, or which message of locales/en.json to show instead. */
type Quote = { text: string } | { message: "prompt" | "offline" } | { message: "failed"; status: number };

// A store, not useState: the compact and expanded slots are separate components, and both read it.
const quote = store<Quote>({ message: "prompt" });

/** The text to show, in the user's language (\`t\` reads it when the component renders). */
function useQuote() {
  const current = useStore(quote);
  return "text" in current ? current.text : t(current.message, "status" in current ? { status: current.status } : {});
}

async function refresh() {
  try {
    const response = await fetch(QUOTE_URL);
    quote.set(response.ok ? { text: await response.text() } : { message: "failed", status: response.status });
  } catch {
    quote.set({ message: "offline" });
  }
  // Beside the notch once there is something to show.
  void notch.setActive(true);
}

function Quote() {
  return (
    <Stack spacing={8} padding={16}>
      <Text value={useQuote()} />
      <Button label={t("refresh")} onPress={refresh} />
    </Stack>
  );
}

export default definePlugin({
  compact: {
    leading: () => <Icon name="message" color="teal" />,
    trailing: () => <Text lines={1} maxWidth={120} value={useQuote()} />,
  },
  expanded: Quote,
});
`,
    "src/index.test.tsx": `${testHeader()}
test("shows the quote it fetched, in the panel and beside the notch", async () => {
  const rendered = await render(plugin, { fetch: [{ url: "https://api.example.com/quote", body: "Stay curious" }] });
  expect(rendered.getTree("compactLeading")).toMatchObject({ type: "Icon", props: { name: "message" } });
  await rendered.expand();
  await rendered.press(rendered.getByText("Refresh"));
  expect(rendered).toContainText("Stay curious");
  expect(rendered.getTree("compactTrailing")).toMatchObject({ type: "Text", props: { value: "Stay curious" } });
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});

test("says so when the server fails", async () => {
  const rendered = await render(plugin, { fetch: [{ url: "https://api.example.com/quote", status: 503 }] });
  await rendered.expand();
  await rendered.press(rendered.getByText("Refresh"));
  expect(rendered).toContainText("The server said 503");
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});
`,
    "locales/en.json": catalog({
      prompt: "Press Refresh for a quote",
      refresh: "Refresh",
      failed: "The server said {status}",
      offline: "Offline",
    }),
  },
};

export const TEMPLATES = { minimal, timer, "network-widget": networkWidget } as const;
export type TemplateName = keyof typeof TEMPLATES;
