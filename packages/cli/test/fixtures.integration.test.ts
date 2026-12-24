import { spawnSync } from "node:child_process";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { matchers, render } from "@notcho/test";
import { beforeAll, expect, it } from "vitest";
import { FIXTURES } from "../src/dev.ts";

expect.extend(matchers);

declare module "vitest" {
  interface Assertion {
    toHaveAlerted(alert?: { plugin?: string; duration?: number | null }): void;
  }
}

// The fixtures `notcho dev --fixtures` adds, bundled with the SDK and run together in the real sandbox.
beforeAll(() => {
  const repo = fileURLToPath(new URL("../../..", import.meta.url));
  const built = spawnSync("cargo", ["build", "--quiet", "-p", "notcho-test-host"], { cwd: repo, encoding: "utf8" });
  expect(built.status, built.stderr).toBe(0);
  process.env.NOTCHO_TEST_HOST = join(repo, "target", "debug", process.platform === "win32" ? "notcho-test-host.exe" : "notcho-test-host");
});

it("loads the fixture plugins together: the compact ones render and the alert expands the notch", async () => {
  const rendered = await render([...FIXTURES]);
  expect(rendered.plugins).toEqual(["dev.notcho.fixture.compact", "dev.notcho.fixture.alert", "dev.notcho.fixture.persistent"]);
  await rendered.advanceTime(0);
  expect(rendered.getTree("compactLeading", "dev.notcho.fixture.compact")?.props).toMatchObject({ value: "Compact" });
  expect(rendered.getTree("compactLeading", "dev.notcho.fixture.persistent")?.props).toMatchObject({ value: "Persistent" });
  expect(rendered).toHaveAlerted({ plugin: "dev.notcho.fixture.alert", duration: 3000 });
  expect(rendered.errors).toEqual([]);
  await rendered.unmount();
});
