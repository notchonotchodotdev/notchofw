// The Windows app's smoke test (T-2103), as hosts/macos/smoke.sh is the Mac's: it builds the app, launches it
// with a temporary profile, checks it reached the core and keeps running, and quits it.
// vitest.integration.config.ts runs this file only on Windows.
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const repo = fileURLToPath(new URL("..", import.meta.url));
const target = process.env.CARGO_TARGET_DIR ?? join(repo, "target");

function build(crate: string) {
  expect(spawnSync("cargo", ["build", "--locked", "-p", crate], { cwd: repo, stdio: "inherit" }).status).toBe(0);
}

/** Runs `command` with `env` until it logs its launch line, then checks it still runs a second later. */
async function keepsRunning(command: readonly string[], env: Record<string, string | undefined>) {
  const [bin = "", ...args] = command;
  const app = spawn(bin, args, { env: { ...process.env, ...env }, stdio: ["ignore", "ignore", "pipe"] });
  let log = "";
  const exited = once(app, "exit");
  try {
    await new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error(`no launch line within 30 s:\n${log}`)), 30_000);
      app.stderr.on("data", (chunk: Buffer) => {
        log += chunk.toString();
        if (/^notcho launched: core /m.test(log)) {
          clearTimeout(timer);
          resolve();
        }
      });
      void exited.then(([code]) => {
        clearTimeout(timer);
        reject(new Error(`the app quit (${code}):\n${log}`));
      });
    });
    await new Promise((resolve) => setTimeout(resolve, 1000));
    expect([app.exitCode, app.signalCode], log).toEqual([null, null]);
  } finally {
    app.kill();
    await exited;
  }
}

/** A fresh profile folder for `run`, removed after it (with retries: Windows may still hold its files). */
async function withProfile(run: (profile: string) => Promise<void>) {
  const profile = mkdtempSync(join(tmpdir(), "notcho smoke "));
  try {
    await run(profile);
  } finally {
    rmSync(profile, { recursive: true, force: true, maxRetries: 10 });
  }
}

if (process.platform === "win32")
  describe("the Windows app", () => {
    it("launches with a temporary profile, reaches the core and keeps running", async () => {
      build("notcho-windows");
      await withProfile((profile) => keepsRunning([join(target, "debug", "notcho-windows.exe")], { LOCALAPPDATA: profile }));
    });
  });
