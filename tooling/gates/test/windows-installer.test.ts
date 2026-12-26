import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, it } from "vitest";

// The Windows installer (spec §22, ADR 0025): an Inno Setup script only the release workflow's Windows runner
// compiles, so what it must keep doing is checked here, on every OS.
const repo = fileURLToPath(new URL("../../..", import.meta.url));
const script = readFileSync(join(repo, "hosts/windows/installer.iss"), "utf8");

/** The lines of `[section]`, without comments and blank lines. */
const section = (name: string) => {
  const [, body = ""] = script.match(new RegExp(`^\\[${name}\\]\\n([\\s\\S]*?)(?=^\\[|(?![\\s\\S]))`, "m")) ?? [];
  return body.split("\n").filter((line) => line.trim() !== "" && !line.startsWith(";"));
};

it("installs for the user alone, on Windows 11, without an administrator", () => {
  const setup = section("Setup");
  expect(setup).toContain("PrivilegesRequired=lowest");
  expect(setup).toContain("DefaultDirName={autopf}\\notcho");
  expect(setup).toContain("MinVersion=10.0.22000");
  expect(setup).toContain("ArchitecturesAllowed=x64compatible");
});

it("keeps its id, so an update replaces the installed app", () => {
  expect(section("Setup")).toContain("AppId={{E445FB9F-070B-4B69-B3C8-734344094B07}");
});

it("is named for the release, and needs the version and the app's folder", () => {
  expect(section("Setup")).toContain("OutputBaseFilename=notcho-{#AppVersion}-setup");
  expect(script).toMatch(/^#ifndef AppVersion\n\s+#error/m);
  expect(script).toMatch(/^#ifndef Source\n\s+#error/m);
});

it("installs notcho.exe with the licences and the third-party notices", () => {
  const files = section("Files").join("\n");
  for (const file of ["notcho.exe", "LICENSE-MIT", "LICENSE-APACHE", "THIRD_PARTY_NOTICES"]) {
    expect(files).toContain(`Source: "{#Source}\\${file}"; DestDir: "{app}"`);
  }
});

it("adds notcho to the Start menu", () => {
  expect(section("Icons")).toContain('Name: "{autoprograms}\\notcho"; Filename: "{app}\\notcho.exe"');
});

it("opens .notchoplugin files with notcho, for this user, and forgets them on uninstall", () => {
  const registry = section("Registry");
  expect(script).toMatch(/^ChangesAssociations=yes$/m);
  expect(registry.every((line) => line.startsWith('Root: HKA; Subkey: "Software\\Classes\\'))).toBe(true);
  expect(registry).toContain(
    'Root: HKA; Subkey: "Software\\Classes\\.notchoplugin\\OpenWithProgids"; ValueType: string; ValueName: "notcho.plugin"; ValueData: ""; Flags: uninsdeletevalue',
  );
  expect(registry).toContain(
    'Root: HKA; Subkey: "Software\\Classes\\notcho.plugin"; ValueType: string; ValueName: ""; ValueData: "notcho plugin"; Flags: uninsdeletekey',
  );
  expect(registry).toContain(
    'Root: HKA; Subkey: "Software\\Classes\\notcho.plugin\\shell\\open\\command"; ValueType: string; ValueName: ""; ValueData: """{app}\\notcho.exe"" ""%1"""',
  );
});

it("keeps the user's plugins, settings and logs when it uninstalls", () => {
  // Inno Setup removes only what it installed; nothing may add %LOCALAPPDATA%\notcho (the data folder) to that.
  expect(script).not.toMatch(/^\[Uninstall(?:Delete|Run)\]/m);
  expect(script.toLowerCase()).not.toContain("{localappdata}");
});

it("starts notcho after an install, and after a silent one only when asked (an update)", () => {
  expect(section("Run")).toContain(
    'Filename: "{app}\\notcho.exe"; Description: "{cm:LaunchProgram,notcho}"; Flags: nowait postinstall; Check: ShouldLaunch',
  );
  expect(script).toMatch(/Result := not WizardSilent or HasParam\('\/LAUNCH'\);/);
});
