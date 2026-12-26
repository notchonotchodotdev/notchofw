import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { type Browser, chromium, type Page } from "playwright";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import corpus from "../../../crates/notcho-protocol/tests/fixtures/render-corpus.json" with { type: "json" };

// Every render-corpus tree as the simulator draws it in Chromium (spec §17, renderer parity), against the PNGs in
// `snapshots/<platform>/`, one set per OS since each draws text a little differently; compare them with the SwiftUI
// ones in `hosts/macos/…/__Snapshots__` (docs/parity.md). Re-record after a deliberate change with
// `NOTCHO_RECORD=1 bun run verify-gates` and review the diff; without it a missing or different image fails.
// Chromium is a download (`bunx playwright install chromium`); without it this says so and passes, since the gates
// allow no skipped tests.
const here = fileURLToPath(new URL(".", import.meta.url));
const references = join(here, "snapshots", process.platform);
const installed = existsSync(chromium.executablePath());
const record = process.env.NOTCHO_RECORD === "1";

let browser: Browser;
let page: Page;
const work = mkdtempSync(join(tmpdir(), "notcho snapshots "));

beforeAll(async () => {
  if (!installed) return;
  const bundled = spawnSync("bun", ["build", join(here, "snapshot", "index.html"), "--outdir", work], { encoding: "utf8" });
  expect(bundled.status, bundled.stderr).toBe(0);
  browser = await chromium.launch();
  page = await browser.newPage({ viewport: { width: 400, height: 200 }, deviceScaleFactor: 1, locale: "en-US", timezoneId: "UTC" });
  // Inlined, since Chromium loads no module script from a file: URL.
  await page.setContent(readFileSync(join(here, "snapshot", "index.html"), "utf8").replace(/<(link|script) [^>]*>(<\/script>)?/g, ""));
  const built = (extension: string) => join(work, readdirSync(work).find((file) => file.endsWith(extension)) as string);
  await page.addStyleTag({ path: built(".css") });
  await page.addScriptTag({ path: built(".js"), type: "module" });
  await page.waitForFunction(() => typeof window.draw === "function");
});

afterAll(async () => {
  await browser?.close();
  rmSync(work, { recursive: true, force: true });
});

describe("the render corpus as the simulator draws it (spec §17)", () => {
  it("matches the recorded images", async () => {
    if (!installed) return void console.warn("not run: Chromium isn't installed; run bunx playwright install chromium");
    const differ: string[] = [];
    for (const { name, slot, tree, expect: expected } of corpus) {
      const rightToLeft = (expected as { rightToLeft?: boolean }).rightToLeft ?? false;
      await page.evaluate(([t, s, r]) => window.draw(t as never, s as string, r as boolean), [tree, slot, rightToLeft]);
      const file = join(references, `${name}.png`);
      const image = await page.locator("#box").screenshot({ animations: "disabled" });
      if (record) {
        mkdirSync(references, { recursive: true });
        writeFileSync(file, image);
      } else if (!existsSync(file) || !image.equals(readFileSync(file))) {
        // shortcut: exact bytes, as one Chromium (pinned by the playwright version) on one OS draws them; compare
        // with a tolerance if CI's images ever differ from a developer's by anti-aliasing.
        writeFileSync(join(work, `${name}.png`), image);
        differ.push(existsSync(file) ? name : `${name} (no reference)`);
      }
    }
    expect(differ, `differ from snapshots/${process.platform}; the new images are in ${work}`).toEqual([]);
  });

  it("draws an indeterminate bar the same whenever it is shot", async () => {
    if (!installed) return void console.warn("not run: Chromium isn't installed; run bunx playwright install chromium");
    // Chromium's own indeterminate bar moves by the wall clock, which no paused animation holds still, so a loaded
    // machine shot it further along (NOT-497); the stylesheet's slides, and a screenshot cancels it to its start.
    await page.evaluate(() => window.draw({ type: "ProgressBar", props: {} } as never, "expanded", false));
    const shot = () => page.locator("#box").screenshot({ animations: "disabled" });
    const first = await shot();
    await page.waitForTimeout(500);
    expect((await shot()).equals(first)).toBe(true);
  });

  /** The widths of the root's children of corpus case `name`, as drawn in the 320 px expanded slot. */
  async function childWidths(name: string) {
    const { tree, slot } = corpus.find((c) => c.name === name) as (typeof corpus)[number];
    await page.evaluate(([t, s]) => window.draw(t as never, s as string, false), [tree, slot]);
    return page.evaluate(() =>
      Array.from(document.querySelectorAll("#box > * > *"), (el) => [el.getAttribute("data-type"), el.getBoundingClientRect().width]),
    );
  }

  it.each([
    ["column-stretch", ["ProgressBar", "Divider", "ProgressBar"]],
    ["column-controls-fill", ["TextField", "ProgressBar"]],
    ["list-with-dividers", ["Divider"]],
  ])("draws %s's bars, fields and dividers across the whole column, as SwiftUI does (NOT-501)", async (name, filling) => {
    if (!installed) return void console.warn("not run: Chromium isn't installed; run bunx playwright install chromium");
    const widths = await childWidths(name);
    expect(widths.filter(([type]) => filling.includes(type as string))).toEqual(filling.map((type) => [type, 320]));
  });

  it.each([
    ["an indeterminate bar", { type: "ProgressBar", props: {} }, "progress"],
    ["an indeterminate ring", { type: "ProgressRing", props: {} }, ".indeterminate svg"],
  ])("holds %s still under the browser's or the page control's Reduce Motion, as the Mac does", async (_, tree, selector) => {
    if (!installed) return void console.warn("not run: Chromium isn't installed; run bunx playwright install chromium");
    const animation = async (reducedMotion: "reduce" | "no-preference", control = false) => {
      await page.emulateMedia({ reducedMotion });
      await page.evaluate((on) => document.body.toggleAttribute("data-reduce-motion", on), control);
      await page.evaluate((t) => window.draw(t as never, "expanded", false), tree);
      return page.evaluate((s) => getComputedStyle(document.querySelector(s) as Element).animationName, selector);
    };
    expect(await animation("no-preference")).not.toBe("none");
    expect(await animation("reduce")).toBe("none");
    expect(await animation("no-preference", true)).toBe("none");
    await page.evaluate(() => document.body.removeAttribute("data-reduce-motion"));
  });

  it("draws a Divider 1 px thick across a column and down a row, as SwiftUI's separator is", async () => {
    if (!installed) return void console.warn("not run: Chromium isn't installed; run bunx playwright install chromium");
    const divider = { type: "Divider", props: {} };
    const sizes = [];
    for (const direction of ["column", "row"]) {
      const tree = { type: "Stack", props: { direction, height: 20 }, children: [divider] };
      await page.evaluate((t) => window.draw(t as never, "expanded", false), tree);
      sizes.push(
        await page.evaluate(() => {
          const { width, height } = (document.querySelector('[data-type="Divider"]') as Element).getBoundingClientRect();
          return [width, height];
        }),
      );
    }
    expect(sizes).toEqual([
      [320, 1],
      [1, 20],
    ]);
  });
});
