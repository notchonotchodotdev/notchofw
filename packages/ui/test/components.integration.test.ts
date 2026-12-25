import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, expect, it } from "vitest";
import { type Rendered, render } from "../../testing/src/index.ts";

// The components in a plugin run by the real core and sandbox through @notcho/test: the core checks every frame
// (§10.2: limits, props, slots), so a component that breaks a rule fails here even if its unit tests pass.
const repo = fileURLToPath(new URL("../../..", import.meta.url));
const work = mkdtempSync(join(tmpdir(), "notcho ui components "));
const testHost = join(repo, "target", "debug", process.platform === "win32" ? "notcho-test-host.exe" : "notcho-test-host");
afterAll(() => rmSync(work, { recursive: true, force: true }));

beforeAll(() => {
  const built = spawnSync("cargo", ["build", "--quiet", "-p", "notcho-test-host"], { cwd: repo, encoding: "utf8" });
  expect(built.status, built.stderr).toBe(0);
  process.env.NOTCHO_TEST_HOST = testHost;
});

const GALLERY = `/** @jsxImportSource @notcho/sdk */
import { definePlugin, Stack, useState } from "@notcho/sdk";
import { Avatar, Badge, Chip, Countdown, InlineAlert, Link, Section, Skeleton, Spinner, Toast } from "@notcho/ui";

function Expanded() {
  const [toast, setToast] = useState(true);
  const [selected, setSelected] = useState(false);
  return (
    <Stack padding={16}>
      <Section title="Gallery">
        <Badge value={3} />
        <Chip label="Work" icon="star" selected={selected} onPress={() => setSelected((s) => !s)} />
        <Avatar name="Ada Lovelace" src="https://example.com/ada.png" />
        <Link href="https://notcho.dev" label="Docs" />
        <Spinner label="Loading" />
        <Countdown endsAt={120_000} label="Focus" />
        <InlineAlert tone="warning" title="Low battery" message="20 % left" action={{ label: "Settings", onPress: () => {} }} />
        {toast && <Toast title="Copied" tone="success" onDismiss={() => setToast(false)} />}
        <Skeleton width={80} />
      </Section>
    </Stack>
  );
}

export default definePlugin({ expanded: Expanded, compact: { trailing: () => <Badge value={100} /> } });
`;

/** A plugin project showing every component, declaring `permissions`, outside the repository. */
function gallery(name: string, permissions: string[]): string {
  const project = join(work, name);
  mkdirSync(join(project, "src"), { recursive: true });
  mkdirSync(join(project, "node_modules", "@notcho"), { recursive: true });
  for (const pkg of ["sdk", "ui"]) symlinkSync(join(repo, "packages", pkg), join(project, "node_modules", "@notcho", pkg), "junction");
  const id = `com.example.${name}`;
  const manifest = { schemaVersion: 1, id, name, version: "1.0.0", category: "widget", presentation: "on-demand" };
  writeFileSync(join(project, "notcho.json"), JSON.stringify({ ...manifest, engines: { notcho: "^1.0.0" }, permissions }));
  writeFileSync(join(project, "src", "index.tsx"), GALLERY);
  return project;
}

async function open(project: string): Promise<Rendered> {
  const rendered = await render(project);
  await rendered.expand();
  return rendered;
}

const withOpenUrl = gallery("gallery", ["openUrl"]);
const without = gallery("no-permission", []);

it("renders every component in frames the core accepts, with nothing VoiceOver can't name", async () => {
  const rendered = await open(withOpenUrl);
  expect(rendered.errors).toEqual([]);
  expect(rendered.accessibilityWarnings).toEqual([]);
  expect(rendered.getTree("compactTrailing")?.children?.[0]?.props).toMatchObject({ value: "99+" });
  await rendered.press(pressable(rendered, "Work"));
  expect(JSON.stringify(rendered.getTree("expanded"))).toContain('"accessibilityState":{"selected":true}');
  await rendered.press(pressable(rendered, "Docs"));
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});

it("keeps the avatar's initials when its image fails (here refused: no network permission)", async () => {
  const rendered = await open(withOpenUrl);
  expect(rendered.getByText("AL").node.props).toMatchObject({ accessibilityHidden: true });
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});

it("dismisses the toast after 4 s, and turns the countdown to the warning tone a minute before zero", async () => {
  const rendered = await open(withOpenUrl);
  const timer = () => all(rendered.getTree("expanded") as Tree).find((n) => n.type === "DateText")?.props;
  expect(timer()).toMatchObject({ style: "timer", countsDown: true, color: "primary" });
  await rendered.advanceTime(4_000);
  expect(() => rendered.getByText("Copied")).toThrow("No element");
  await rendered.advanceTime(56_000);
  expect(timer()).toMatchObject({ color: "orange" });
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});

it("says the openUrl permission is missing when a link is pressed in a plugin that doesn't declare it", async () => {
  const rendered = await open(without);
  await rendered.press(pressable(rendered, "Docs"));
  expect(rendered.errors.map((e) => e.message).join("\n")).toContain("add `openUrl` to permissions in notcho.json");
  await rendered.unmount();
});

type Tree = NonNullable<ReturnType<Rendered["getTree"]>>;
const all = (node: Tree): Tree[] => [node, ...(node.children ?? []).flatMap(all)];

/** The innermost `Pressable` holding the text `text`, to press as a click on it does. */
function pressable(rendered: Rendered, text: string) {
  const element = rendered.getByText(text);
  const holds = (node: Tree): boolean => (node.type === "Text" && node.props.value === text) || (node.children ?? []).some(holds);
  const node = all(rendered.getTree("expanded") as Tree)
    .filter((n) => n.type === "Pressable" && holds(n))
    .at(-1) as Tree;
  return { ...element, node, path: `the Pressable around "${text}"` };
}
