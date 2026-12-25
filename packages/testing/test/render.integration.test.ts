import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, expect, it } from "vitest";
import { matchers, render } from "../src/index.ts";

expect.extend(matchers);

declare module "vitest" {
  interface Assertion {
    toHaveAlerted(alert?: { plugin?: string; duration?: number | null }): void;
  }
}

// The real chain: `bun build` bundles a plugin with the SDK, and the cargo-built test host runs it in QuickJS.
const repo = fileURLToPath(new URL("../../..", import.meta.url));
const fixture = (name: string) => fileURLToPath(new URL(`./fixtures/${name}`, import.meta.url));
const work = mkdtempSync(join(tmpdir(), "notcho test render "));
afterAll(() => rmSync(work, { recursive: true, force: true }));

beforeAll(() => {
  const built = spawnSync("cargo", ["build", "--quiet", "-p", "notcho-test-host"], { cwd: repo, encoding: "utf8" });
  expect(built.status, built.stderr).toBe(0);
  const exe = process.platform === "win32" ? "notcho-test-host.exe" : "notcho-test-host";
  process.env.NOTCHO_TEST_HOST = join(repo, "target", "debug", exe);
});

it("renders a plugin's first frame from the real sandbox", async () => {
  const rendered = await render(fixture("counter"));
  const tree = rendered.frames[0]?.slots.expanded;
  expect(tree?.children?.[0]?.props).toMatchObject({ value: "Count 0" });
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});

it("renders several plugins on the display given", async () => {
  const display = {
    id: "ext",
    bounds: { x: 0, y: 0, width: 1920, height: 1080 },
    scale: 1,
    notch: null,
    menuBarHeight: 24,
    isBuiltin: false,
  };
  const rendered = await render([fixture("counter"), fixture("greeter")], { display });
  expect(rendered.plugins).toEqual(["dev.example.counter", "dev.example.greeter"]);
  const greeting = rendered.frames.find((frame) => frame.plugin === "dev.example.greeter");
  expect(greeting?.slots.compactLeading?.props).toMatchObject({ value: "Hello on 1920 pt" });
  await rendered.unmount();
});

it("shows a build error with its source location", async () => {
  const project = join(work, "broken plugin");
  mkdirSync(join(project, "src"), { recursive: true });
  writeFileSync(join(project, "notcho.json"), "{}");
  writeFileSync(join(project, "src", "index.ts"), "const x = ;\n");
  await expect(render(project)).rejects.toThrow(/Building .*broken plugin failed:[\s\S]*index\.ts:1:11/);
});

it("presses a button after expanding, and the real SDK re-renders", async () => {
  const rendered = await render(fixture("counter"));
  await expect(rendered.press(rendered.getByText("Add"))).rejects.toThrow("not visible while the notch is idle");
  await rendered.expand();
  expect(rendered.state).toBe("expanding");
  await rendered.press(rendered.getByText("Add"));
  expect(rendered.getByText("Count 1").plugin).toBe("dev.example.counter");
  await rendered.collapse();
  expect(rendered.state).toBe("collapsing");
  await rendered.pressHotkey();
  expect(rendered.state).toBe("expanding");
  await rendered.unmount();
});

it("advances virtual time through plugin timers and the notch's own", async () => {
  const rendered = await render(fixture("ticker"));
  await rendered.advanceTime(2500);
  expect(rendered.getByText("2 s on 1512 pt").plugin).toBe("dev.example.ticker");
  await rendered.sleep();
  await rendered.advanceTime(10_000);
  expect(() => rendered.getByText("2 s on 1512 pt")).not.toThrow();
  await rendered.wake();
  // The interval missed ten periods asleep and fires once on wake.
  expect(() => rendered.getByText("3 s on 1512 pt")).not.toThrow();
  await rendered.setDisplays([
    { id: "ext", bounds: { x: 0, y: 0, width: 1920, height: 1080 }, scale: 1, notch: null, menuBarHeight: 24, isBuiltin: false },
  ]);
  expect(() => rendered.getByText("3 s on 1920 pt")).not.toThrow();
  await rendered.hover();
  await rendered.advanceTime(150);
  expect(rendered.state).toBe("expanding");
  await rendered.advanceTime(1000);
  expect(rendered.state).toBe("expanded");
  await rendered.unmount();
});

it("sends input to the notch's display, wherever it is in the list", async () => {
  const builtIn = {
    id: "built-in",
    bounds: { x: 0, y: 0, width: 1512, height: 982 },
    scale: 2,
    notch: { x: 662, y: 0, width: 188, height: 32 },
    menuBarHeight: 37,
    isBuiltin: true,
  };
  const ext = {
    id: "ext",
    bounds: { x: 1512, y: 0, width: 1920, height: 1080 },
    scale: 1,
    notch: null,
    menuBarHeight: 24,
    isBuiltin: false,
  };
  const rendered = await render(fixture("counter"));
  for (const displays of [
    [ext, builtIn],
    [builtIn, ext],
  ]) {
    await rendered.setDisplays(displays);
    await rendered.expand();
    expect(rendered.state).toBe("expanding");
    await rendered.collapse();
    await rendered.advanceTime(1000);
    expect(rendered.state).toBe("idle");
  }
  await rendered.unmount();
});

it("tells who owns the compact slots: a pinned plugin, unless a persistent one comes first", async () => {
  const hello = join(repo, "examples", "hello-notch");
  const ids = { greeter: "dev.example.greeter", hello: "dev.notcho.examples.hello-notch" };
  const pin = async (rendered: Awaited<ReturnType<typeof render>>, label: string) => {
    await rendered.expand();
    await rendered.press(rendered.getByText(label));
    await rendered.collapse();
    await rendered.advanceTime(1000);
  };
  // A widget pinned outranks the ambient greeter, which is always active.
  const rendered = await render([fixture("greeter"), hello]);
  expect(rendered.visible).toEqual({ compact: ids.greeter, page: null, pages: [] });
  await pin(rendered, "Pin the clock");
  expect(rendered.visible.compact).toBe(ids.hello);
  await pin(rendered, "Unpin the clock");
  expect(rendered.visible.compact).toBe(ids.greeter);
  await rendered.unmount();
  // The user's order puts the greeter first, so pinning changes nothing.
  const ordered = await render([fixture("greeter"), hello], { settings: { priorityOrder: [ids.greeter] } });
  await pin(ordered, "Pin the clock");
  expect(ordered.visible.compact).toBe(ids.greeter);
  await ordered.unmount();
});

it("seeds the store and the clipboard, and sees what the plugin copies", async () => {
  const rendered = await render(fixture("notes"), { storage: { "dev.example.notes": { count: 40 } }, clipboard: "2" });
  await rendered.expand();
  await rendered.press(rendered.getByText("Copy"));
  expect(() => rendered.getByText("Count 42")).not.toThrow();
  expect(rendered.clipboard).toBe("40");
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});

it("answers the SDK's fetch from the mocks, behind the plugin's network.hosts", async () => {
  const fetch = [
    { url: "https://api.example.com/today", body: "Sunny" },
    { url: "https://elsewhere.example.org/today", body: "Leaked" },
  ];
  const rendered = await render(fixture("weather"), { fetch });
  await rendered.expand();
  await rendered.press(rendered.getByText("Today"));
  expect(() => rendered.getByText("200 Sunny")).not.toThrow();
  await rendered.press(rendered.getByText("Elsewhere"));
  expect(() => rendered.getByText("NetworkBlockedError")).not.toThrow();
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});

it("sets the wall clock the plugin's Date reads, and time moves it on", async () => {
  const rendered = await render(fixture("clock"));
  await rendered.expand();
  await rendered.setClock(new Date("2026-12-23T09:30:00Z"));
  await rendered.advanceTime(1500);
  await rendered.press(rendered.getByText("Read"));
  expect(() => rendered.getByText("2026-12-23T09:30:01.500Z")).not.toThrow();
  await rendered.unmount();
});

it("starts the wall clock at the time given, so the first render reads it", async () => {
  const rendered = await render(fixture("clock"), { clock: new Date("2026-12-23T09:30:00Z") });
  expect(() => rendered.getByText("Loaded 2026-12-23T09:30:00.000Z")).not.toThrow();
  await rendered.unmount();
});

it("runs plugins as macOS in the test environment unless the test picks another OS", async () => {
  const mac = await render(fixture("platform"));
  expect(() => mac.getByText("macos test macOS true test true")).not.toThrow();
  await mac.unmount();
  const windows = await render(fixture("platform"), { platform: "windows" });
  expect(() => windows.getByText("windows test macOS false test true")).not.toThrow();
  await windows.unmount();
});

it("gives plugins fixed preferences unless the test sets some, and re-renders on a change without remounting", async () => {
  const rendered = await render(fixture("preferences"), { preferences: { languages: ["ar", "en"], layoutDirection: "rtl" } });
  expect(() => rendered.getByText("ar,en rtl light false false mounted 1")).not.toThrow();
  await rendered.setPreferences({ colorScheme: "dark", reduceMotion: true });
  expect(() => rendered.getByText("ar,en rtl dark true false mounted 1")).not.toThrow();
  await rendered.unmount();
  const fixed = await render(fixture("preferences"));
  expect(() => fixed.getByText("en ltr light false false mounted 1")).not.toThrow();
  await fixed.unmount();
});

it("translates with the user's languages, the host's plural rules, and English for what a catalog lacks", async () => {
  const rendered = await render(fixture("translated"), { preferences: { languages: ["fr-CA"] } });
  expect(() => rendered.getByText("Bonjour, Ada")).not.toThrow();
  expect(() => rendered.getByText("3 fichiers ltr")).not.toThrow();
  expect(() => rendered.getByText("Missing")).not.toThrow();
  expect(() => rendered.getByText("nowhere")).not.toThrow();
  await rendered.setPreferences({ languages: ["ar-EG"], layoutDirection: "rtl" });
  expect(() => rendered.getByText("مرحبا Ada")).not.toThrow();
  expect(() => rendered.getByText("3 ملفات rtl")).not.toThrow();
  expect(rendered.errors).toEqual([]);
  const warned = rendered.logs.filter((log) => log.message.includes('t("nowhere")'));
  expect(warned.map((log) => log.message)).toEqual(['t("nowhere"): no message has this id in fr, en; showing the id']);
  await rendered.unmount();
});

it("shows an alert once collapse() has moved the pointer off the notch", async () => {
  const rendered = await render(fixture("alarm"));
  await rendered.expand();
  await rendered.press(rendered.getByText("Ring"));
  await rendered.collapse();
  // The panel settles closed, then the alert opens it.
  await rendered.advanceTime(2000);
  expect(rendered.state).toBe("expanded");
  await rendered.advanceTime(4000);
  expect(rendered.state).toBe("idle");
  await rendered.unmount();
});

it("counts an alert asked for behind the open panel that waited out its 60 s", async () => {
  const rendered = await render(fixture("alarm"));
  expect(rendered).not.toHaveAlerted();
  await rendered.expand();
  await rendered.press(rendered.getByText("Ring"));
  await rendered.advanceTime(60_000);
  expect(rendered).toHaveAlerted({ plugin: "dev.example.alarm", duration: 3000 });
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});
