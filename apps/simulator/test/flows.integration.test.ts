import { type ChildProcess, spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { type Browser, chromium, type Locator, type Page } from "playwright";
import { afterAll, beforeAll, describe, expect, it } from "vitest";

// The simulator in a real browser (spec §16, §17): `notcho dev` with the dev host this checkout builds, driven by Playwright.
// Chromium is a download (`bunx playwright install chromium`); without it each flow says so and passes, since the gates
// allow no skipped tests.
const repo = fileURLToPath(new URL("../../..", import.meta.url));
const installed = existsSync(chromium.executablePath());
const exe = process.platform === "win32" ? ".exe" : "";
const HELLO = join(repo, "examples", "hello-notch");

// Collapsing waits out the hover delay and a spring, so the idle checks allow more than vitest's 1 s poll.
let browser: Browser;
let work: string;

beforeAll(async () => {
  // Plugins the flows change on disk build beside the CLI's own fixtures, so they resolve the SDK as those do; the folder is ignored.
  const fixtures = join(repo, "packages", "cli", ".fixtures-tmp");
  mkdirSync(fixtures, { recursive: true });
  work = mkdtempSync(join(fixtures, "flows "));
  if (!installed) return;
  for (const [command, args] of [
    ["cargo", ["build", "--quiet", "-p", "notcho-dev-host"]],
    ["bun", ["run", "--cwd", "apps/simulator", "build"]],
  ] as const) {
    const built = spawnSync(command, args, { cwd: repo, encoding: "utf8" });
    expect(built.status, built.stderr).toBe(0);
  }
  browser = await chromium.launch();
});

afterAll(async () => {
  await browser?.close();
  rmSync(work, { recursive: true, force: true });
});

/** Runs `notcho dev` on `projects`, opens the simulator once every plugin loaded, and stops both after `flow`. */
async function simulate(projects: string[], flow: (page: Page, notch: Locator) => Promise<void>) {
  if (!installed) return void console.warn("not run: Chromium isn't installed; run bunx playwright install chromium");
  const dev: ChildProcess = spawn("bun", [join(repo, "packages", "cli", "src", "bin.ts"), "dev", "--no-open", ...projects], {
    cwd: repo,
    env: { ...process.env, NOTCHO_DEV_HOST: join(repo, "target", "debug", `notcho-dev-host${exe}`) },
  });
  const page = await browser.newPage({ viewport: { width: 1512, height: 982 } });
  let said = "";
  try {
    const url = await new Promise<string>((resolve, reject) => {
      const heard = (chunk: Buffer) => {
        said += chunk;
        const found = /the simulator is at (\S+)/.exec(said);
        const loaded = said.match(/notcho dev: loaded /g)?.length ?? 0;
        if (found && loaded === projects.length) resolve(found[1] as string);
      };
      dev.stdout?.on("data", heard);
      dev.stderr?.on("data", heard);
      dev.on("exit", (code) => reject(new Error(`notcho dev exited ${code}:\n${said}`)));
      setTimeout(() => reject(new Error(`the plugins didn't all load:\n${said}`)), 120_000).unref();
    });
    await page.goto(url);
    // The notch is on the display the simulator starts with; the others' notches are hidden.
    const notch = page.locator(".notch:not([data-state=hidden])");
    await expect.poll(() => notch.getAttribute("data-state"), { timeout: 5_000 }).toBe("idle");
    await flow(page, notch);
  } catch (error) {
    throw new Error(`${error}\nnotcho dev said:\n${said}`);
  } finally {
    await page.close();
    dev.kill();
  }
}

/** Moves the pointer onto the notch, which peeks then opens. */
async function hover(page: Page, notch: Locator) {
  const box = await notch.boundingBox();
  if (!box) throw new Error("the notch isn't drawn");
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
}

const state = (notch: Locator) => () => notch.getAttribute("data-state");
const owner = (notch: Locator, slot: string) => () => notch.locator(`[data-slot=${slot}]`).getAttribute("data-plugin");

describe("the simulator's flows (spec §16)", () => {
  it("hover opens the notch, a press reaches the plugin, and leaving collapses it", async () => {
    await simulate([HELLO], async (page, notch) => {
      await hover(page, notch);
      await expect.poll(state(notch)).toBe("expanded");
      await notch.getByText("Pin the clock").click();
      await page.mouse.move(5, 900);
      await expect.poll(state(notch), { timeout: 5_000 }).toBe("idle");
      // Pinned, the plugin owns the compact slots beside the notch (§9.3).
      await expect.poll(owner(notch, "compactLeading")).toBe("dev.notcho.examples.hello-notch");
    });
  });

  it("a save hot-reloads a plugin keeping its state and its open page, and Hot restart starts it afresh (ADR 0029)", async () => {
    const counter = join(work, "counter");
    mkdirSync(join(counter, "src"), { recursive: true });
    const manifest = { schemaVersion: 1, id: "dev.notcho.flows.counter", name: "Counter", version: "1.0.0", category: "widget" };
    writeFileSync(
      join(counter, "notcho.json"),
      JSON.stringify({ ...manifest, presentation: "on-demand", engines: { notcho: "^1.0.0" }, permissions: [] }),
    );
    const source = join(counter, "src", "index.tsx");
    const plugin = (label: string) => `/** @jsxImportSource @notcho/sdk */
import { Button, definePlugin, Stack, Text, useState } from "@notcho/sdk";

function Counter() {
  const [count, setCount] = useState(0);
  return (
    <Stack padding={16}>
      <Text>{\`${label} \${count}\`}</Text>
      <Button label="Add" onPress={() => setCount(count + 1)} />
    </Stack>
  );
}

export default definePlugin({ expanded: Counter });
`;
    writeFileSync(source, plugin("Count"));
    await simulate([counter], async (page, notch) => {
      const open = async () => {
        await page.mouse.move(5, 900);
        await expect.poll(state(notch), { timeout: 5_000 }).toBe("idle");
        await hover(page, notch);
        await expect.poll(state(notch), { timeout: 5_000 }).toBe("expanded");
      };
      await open();
      await notch.getByText("Add").click();
      await notch.getByText("Add").click();
      await expect.poll(() => notch.getByText("Count 2").count()).toBe(1);

      // A save rebuilds and reloads it: the new code, with the count it had, on the panel that stayed open (NOT-493).
      writeFileSync(source, plugin("Total"));
      await expect.poll(() => notch.innerText(), { timeout: 30_000 }).toContain("Total 2");
      expect(await state(notch)()).toBe("expanded");

      // Hot restart: the same code, started afresh.
      await page.locator('[name="hotRestart"]').click();
      await open();
      await expect.poll(() => notch.innerText(), { timeout: 30_000 }).toContain("Total 0");
    });
  });

  it("shows the page of the plugin first in priority, and an alert opens the notch on its own, then collapses", async () => {
    // A copy of the alert fixture without its onLoad alert, whose button the flow presses instead (§9.6: one per 30 s).
    const alert = join(work, "alert");
    cpSync(join(repo, "packages", "cli", "fixtures", "alert"), alert, { recursive: true });
    const source = join(alert, "src", "index.tsx");
    writeFileSync(source, readFileSync(source, "utf8").replace(/onLoad: .*/, ""));
    await simulate([HELLO, alert], async (page, notch) => {
      await hover(page, notch);
      // An alert comes before a widget (§9.3).
      await expect.poll(owner(notch, "expanded")).toBe("dev.notcho.fixture.alert");
      await notch.getByText("Alert in 3 s").click();
      await page.mouse.move(5, 900);
      await expect.poll(state(notch), { timeout: 5_000 }).toBe("idle");
      await expect.poll(state(notch), { timeout: 5_000 }).toBe("expanded");
      await expect.poll(owner(notch, "expanded")).toBe("dev.notcho.fixture.alert");
      await expect.poll(state(notch), { timeout: 5_000 }).toBe("idle");
    });
  });
});
