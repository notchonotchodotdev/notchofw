/** A template: what its manifest adds, and its source files. */
export interface Template {
  /** Manifest fields beyond the common ones; `permissions` lists what the code uses. */
  manifest: { permissions: string[]; network?: { hosts: string[] } };
  /** Project-relative path → contents. */
  files: Record<string, string>;
}

// The tests find the plugin from their own file, so they run from any working directory.
const TEST_HEADER = `import { expect, test } from "bun:test";
import { fileURLToPath } from "node:url";
import { render } from "@notcho/test";

const plugin = fileURLToPath(new URL("..", import.meta.url));
`;

const minimal: Template = {
  manifest: { permissions: [] },
  files: {
    "src/index.tsx": `import { definePlugin, Text } from "@notcho/sdk";

function Hello() {
  return <Text>Hello from the notch</Text>;
}

export default definePlugin({ expanded: Hello });
`,
    "src/index.test.tsx": `${TEST_HEADER}
test("says hello", async () => {
  const rendered = await render(plugin);
  expect(() => rendered.getByText("Hello from the notch")).not.toThrow();
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});
`,
  },
};

const timer: Template = {
  manifest: { permissions: [] },
  files: {
    "src/index.tsx": `import { Button, definePlugin, Stack, Text, useEffect, useState } from "@notcho/sdk";

const START_SECONDS = 25 * 60;

/** \`m:ss\`, as a timer reads. */
function format(seconds: number) {
  return \`\${Math.floor(seconds / 60)}:\${String(seconds % 60).padStart(2, "0")}\`;
}

function Timer() {
  const [left, setLeft] = useState(START_SECONDS);
  const [running, setRunning] = useState(false);
  useEffect(() => {
    if (!running) return;
    const tick = setInterval(() => setLeft((seconds) => Math.max(0, seconds - 1)), 1000);
    return () => clearInterval(tick);
  }, [running]);
  const reset = () => {
    setRunning(false);
    setLeft(START_SECONDS);
  };
  return (
    <Stack>
      <Text>{format(left)}</Text>
      <Button label={running ? "Pause" : "Start"} onPress={() => setRunning(!running)} />
      <Button label="Reset" onPress={reset} />
    </Stack>
  );
}

export default definePlugin({ expanded: Timer });
`,
    "src/index.test.tsx": `${TEST_HEADER}
test("counts down once started, and resets", async () => {
  const rendered = await render(plugin);
  await rendered.expand();
  await rendered.press(rendered.getByText("Start"));
  await rendered.advanceTime(3000);
  expect(() => rendered.getByText("24:57")).not.toThrow();
  await rendered.press(rendered.getByText("Reset"));
  expect(() => rendered.getByText("25:00")).not.toThrow();
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});
`,
  },
};

const networkWidget: Template = {
  manifest: { permissions: ["network"], network: { hosts: ["api.example.com"] } },
  files: {
    "src/index.tsx": `import { Button, definePlugin, Stack, Text, useState } from "@notcho/sdk";

// Every host the plugin fetches from is listed in notcho.json's network.hosts.
const QUOTE_URL = "https://api.example.com/quote";

function Quote() {
  const [quote, setQuote] = useState("Press Refresh for a quote");
  const refresh = async () => {
    try {
      const response = await fetch(QUOTE_URL);
      setQuote(response.ok ? await response.text() : \`The server said \${response.status}\`);
    } catch {
      setQuote("Offline");
    }
  };
  return (
    <Stack>
      <Text>{quote}</Text>
      <Button label="Refresh" onPress={refresh} />
    </Stack>
  );
}

export default definePlugin({ expanded: Quote });
`,
    "src/index.test.tsx": `${TEST_HEADER}
test("shows the quote it fetched", async () => {
  const rendered = await render(plugin, { fetch: [{ url: "https://api.example.com/quote", body: "Stay curious" }] });
  await rendered.expand();
  await rendered.press(rendered.getByText("Refresh"));
  expect(() => rendered.getByText("Stay curious")).not.toThrow();
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});
`,
  },
};

export const TEMPLATES = { minimal, timer, "network-widget": networkWidget } as const;
export type TemplateName = keyof typeof TEMPLATES;
