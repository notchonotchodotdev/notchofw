// The Windows and Linux apps' smoke tests (T-2103, T-2202), as hosts/macos/smoke.sh is the Mac's: each builds
// its app, launches it with a temporary profile, checks it reached the core and keeps running, and quits it.
// vitest.integration.config.ts runs this file only on those OSes.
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
  // An undefined variable is left out, so the app doesn't see the test's own.
  const vars = Object.entries({ ...process.env, ...env }).filter((entry): entry is [string, string] => entry[1] !== undefined);
  const app = spawn(bin, args, { env: Object.fromEntries(vars), stdio: ["ignore", "ignore", "pipe"] });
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
      // USERPROFILE too: the hosting handoff's shared folder is under it (spec §15.8).
      const profile = (folder: string) => ({ LOCALAPPDATA: folder, USERPROFILE: folder });
      await withProfile((folder) => keepsRunning([join(target, "debug", "notcho-windows.exe")], profile(folder)));
    });
  });

/** Runs `run` with the display of a headless X server, which picks a free display and writes its number to fd 3. */
async function withXvfb(run: (display: string) => Promise<void>) {
  const xvfb = spawn("Xvfb", ["-displayfd", "3", "-nolisten", "tcp"], { stdio: ["ignore", "ignore", "inherit", "pipe"] });
  const exited = once(xvfb, "exit");
  try {
    const started = await Promise.race([once(xvfb.stdio[3] as NodeJS.ReadableStream, "data"), exited.then(() => undefined)]);
    if (started === undefined) throw new Error("Xvfb quit before it started");
    const [number] = started as [Buffer];
    await run(`:${number.toString().trim()}`);
  } finally {
    xvfb.kill();
    await exited;
  }
}

if (process.platform === "linux")
  describe("the Linux app", () => {
    it("launches on a headless X server with a temporary home, reaches the core and keeps running", async () => {
      build("notcho-linux");
      await withXvfb(async (display) => {
        // A session bus that can't be reached (not none, which GLib may autolaunch one for): a notcho already running on the
        // desktop's would take the launch (one app per id), and the test's app would quit.
        const bus = "unix:path=/dev/null/no-bus";
        const env = { XDG_DATA_HOME: undefined, WAYLAND_DISPLAY: undefined, DBUS_SESSION_BUS_ADDRESS: bus, DISPLAY: display };
        await withProfile((home) => keepsRunning([join(target, "debug", "notcho-linux")], { ...env, HOME: home }));
      });
    });

    // The render corpus as the Linux renderer draws it, against hosts/linux/snapshots (spec §17). Differing images go to
    // $SNAPSHOT_ARTIFACTS, which CI uploads as `linux-snapshot-failures`; with no reference recorded yet, every image goes
    // there and the test passes, saying so (hosts/linux/examples/corpus.rs).
    it("draws the render corpus as recorded", async () => {
      expect(
        spawnSync("cargo", ["build", "--locked", "-p", "notcho-linux", "--example", "corpus"], { cwd: repo, stdio: "inherit" }).status,
      ).toBe(0);
      const artifacts = process.env.SNAPSHOT_ARTIFACTS ?? join(tmpdir(), "notcho-linux-snapshots");
      await withXvfb(async (display) => {
        const references = join(repo, "hosts", "linux", "snapshots");
        // X11 and the cairo renderer: the same pixels on every runner, with no GPU.
        const vars = { ...process.env, WAYLAND_DISPLAY: undefined, DISPLAY: display, GDK_BACKEND: "x11", GSK_RENDERER: "cairo" };
        const env = Object.fromEntries(Object.entries(vars).filter((entry): entry is [string, string] => entry[1] !== undefined));
        const run = spawnSync(join(target, "debug", "examples", "corpus"), [references, artifacts], { env, encoding: "utf8" });
        expect(run.status, run.stderr).toBe(0);
      });
    });
  });
