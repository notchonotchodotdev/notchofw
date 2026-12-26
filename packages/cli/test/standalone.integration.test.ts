import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";

// `notcho build --app` on a real project with a real native notcho, from a small template with a real executable:
// the bundle's Info.plist, icon, plugin and config, and on macOS its ad hoc signature (spec §15.8, §18).
const repo = fileURLToPath(new URL("../../..", import.meta.url));
const notcho = join(repo, "packages", "cli", "src", "bin.ts");
const project = join(repo, "examples", "hello-notch");
const app = join(project, "dist", "Hello Notch.app");
const packed = join(project, "dev.notcho.examples.hello-notch-1.0.0.notchoplugin");
const mac = process.platform === "darwin";
let template: string;

/** A template like @notcho/app-macos at the CLI's version: an app whose executable is `true`, with its checksums. */
function makeTemplate(): string {
  const dir = mkdtempSync(join(tmpdir(), "notcho template "));
  const files: Record<string, string | Buffer> = {
    "notcho.app/Contents/Info.plist": `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
\t<key>CFBundleExecutable</key>
\t<string>notcho</string>
\t<key>CFBundlePackageType</key>
\t<string>APPL</string>
\t<key>CFBundleName</key>
\t<string>notcho</string>
\t<key>LSUIElement</key>
\t<true/>
</dict>
</plist>
`,
    "notcho.app/Contents/MacOS/notcho": mac ? readFileSync("/usr/bin/true") : "binary",
    "notcho.entitlements": readFileSync(join(repo, "hosts", "macos", "NotchoHost", "notcho.entitlements")),
  };
  const sums: string[] = [];
  for (const [file, data] of Object.entries(files)) {
    const path = join(dir, ...file.split("/"));
    mkdirSync(join(path, ".."), { recursive: true });
    writeFileSync(path, data, { mode: 0o755 });
    sums.push(`${createHash("sha256").update(data).digest("hex")}  ${file}\n`);
  }
  const { version } = JSON.parse(readFileSync(join(repo, "packages", "cli", "package.json"), "utf8")) as { version: string };
  writeFileSync(join(dir, "package.json"), JSON.stringify({ version }));
  writeFileSync(join(dir, "SHA256SUMS"), sums.join(""));
  return dir;
}

beforeAll(() => {
  const built = spawnSync("cargo", ["build", "--quiet", "-p", "notcho-cli", "-p", "notcho-test-host"], { cwd: repo, encoding: "utf8" });
  expect(built.status, built.stderr).toBe(0);
  template = makeTemplate();
});

afterAll(() => {
  rmSync(template, { recursive: true, force: true });
  rmSync(app, { recursive: true, force: true });
  rmSync(packed, { force: true });
});

describe("notcho build --app on a real project", () => {
  it("assembles the app: Info.plist, icon, plugin and config, signed ad hoc on macOS", () => {
    const run = spawnSync("bun", [notcho, "build", "--app"], {
      cwd: project,
      encoding: "utf8",
      env: { ...process.env, NOTCHO_APP_TEMPLATE: template },
    });
    expect(run.status, `${run.stdout}${run.stderr}`).toBe(0);
    expect(run.stdout).toContain("notcho build --app: wrote dist/Hello Notch.app");

    const plist = readFileSync(join(app, "Contents", "Info.plist"), "utf8");
    for (const [key, value] of [
      ["CFBundleName", "Hello Notch"],
      ["CFBundleIdentifier", "dev.notcho.examples.hello-notch"],
      ["CFBundleShortVersionString", "1.0.0"],
      ["LSApplicationCategoryType", "public.app-category.utilities"],
      ["LSMinimumSystemVersion", "14.0"],
      ["CFBundleIconFile", "AppIcon"],
    ]) {
      expect(plist).toContain(`<key>${key}</key>\n\t<string>${value}</string>`);
    }
    expect(plist).not.toContain("NSHumanReadableCopyright");
    expect(readFileSync(join(app, "Contents", "Resources", "Plugins", "dev.notcho.examples.hello-notch-1.0.0.notchoplugin"))).toEqual(
      readFileSync(packed),
    );
    expect(JSON.parse(readFileSync(join(app, "Contents", "Resources", "notcho-app.json"), "utf8")).plugin).toBe(
      "Plugins/dev.notcho.examples.hello-notch-1.0.0.notchoplugin",
    );
    const icon = readFileSync(join(app, "Contents", "Resources", "AppIcon.icns"));
    expect(icon.subarray(0, 4).toString()).toBe("icns");

    if (!mac) return;
    expect(spawnSync("plutil", ["-lint", join(app, "Contents", "Info.plist")]).status).toBe(0);
    // macOS reads the icon: its largest image is 1024 px.
    expect(
      spawnSync("sips", ["-g", "pixelWidth", join(app, "Contents", "Resources", "AppIcon.icns")], { encoding: "utf8" }).stdout,
    ).toContain("pixelWidth: 1024");
    const verify = spawnSync("codesign", ["--verify", "--strict", "--verbose=2", app], { encoding: "utf8" });
    expect(verify.status, verify.stderr).toBe(0);
    const entitlements = spawnSync("codesign", ["-d", "--entitlements", "-", "--xml", app], { encoding: "utf8" });
    expect(entitlements.stdout).toContain("com.apple.security.app-sandbox");
    // The hosting handoff's shared folder (ADR 0030), and no other file exception.
    expect(entitlements.stdout).toContain("<string>/Library/Application Support/dev.notchonotcho.handoff/</string>");
  });

  it("copies the template's files, the executable still executable", () => {
    if (process.platform === "win32") return;
    expect(statSync(join(app, "Contents", "MacOS", "notcho")).mode & 0o111).toBe(0o111);
  });
});
