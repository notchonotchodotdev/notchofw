import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { nativeBinary, PLATFORM_PACKAGES } from "../src/native.ts";
import { fakePorts } from "./fakes.ts";

const modules = join("/", "Users", "me with space", ".bun", "install", "cache", "node_modules");

function ports(platform: NodeJS.Platform, arch: NodeJS.Architecture, files: string[] = []) {
  return fakePorts({
    platform,
    arch,
    packages: {
      "@notcho/cli-darwin-arm64": join(modules, "@notcho", "cli-darwin-arm64"),
      "@notcho/cli-win32-x64": join("C:\\", "npm cache", "cli-win32-x64"),
    },
    files: Object.fromEntries(files.map((file) => [file, ""])),
  }).ports;
}

describe("the native notcho binary (spec §18)", () => {
  it.each([
    ["darwin", "arm64", "@notcho/cli-darwin-arm64"],
    ["darwin", "x64", "@notcho/cli-darwin-x64"],
    ["win32", "x64", "@notcho/cli-win32-x64"],
    ["linux", "x64", "@notcho/cli-linux-x64"],
    ["linux", "arm64", "@notcho/cli-linux-arm64"],
  ] as const)("comes from a package per platform: %s %s", (platform, arch, name) => {
    expect(PLATFORM_PACKAGES[`${platform}-${arch}`]).toBe(name);
  });

  it("is found in its platform package, wherever bunx or a local install put it", () => {
    const binary = join(modules, "@notcho", "cli-darwin-arm64", "bin", "notcho");
    expect(nativeBinary(ports("darwin", "arm64", [binary]))).toEqual({ path: binary });
  });

  it("is notcho.exe on Windows, in a path with spaces", () => {
    const binary = join("C:\\", "npm cache", "cli-win32-x64", "bin", "notcho.exe");
    expect(nativeBinary(ports("win32", "x64", [binary]))).toEqual({ path: binary });
  });

  it.each([
    ["win32", "arm64"],
    ["linux", "ia32"],
    ["freebsd", "x64"],
  ] as const)("is refused clearly on an unsupported platform: %s %s", (platform, arch) => {
    expect(nativeBinary(ports(platform, arch))).toEqual({
      error: `notcho has no prebuilt binary for ${platform} ${arch}: it runs on macOS arm64/x64, Windows x64 and Linux x64/arm64`,
    });
  });

  it("says to reinstall when the platform package wasn't installed", () => {
    expect(nativeBinary(ports("linux", "x64"))).toEqual({
      error:
        "@notcho/cli-linux-x64 isn't installed: reinstall @notcho/cli with its optional dependencies (not --omit=optional or --no-optional)",
    });
  });

  it("says to reinstall when the package is there but its binary isn't", () => {
    expect(nativeBinary(ports("darwin", "arm64"))).toEqual({
      error: `${join(modules, "@notcho", "cli-darwin-arm64", "bin", "notcho")} is missing: reinstall @notcho/cli with its optional dependencies (not --omit=optional or --no-optional)`,
    });
  });

  it.each([
    ["an npm folder outside packaging", join("/", "work", "npm", "darwin-arm64")],
    ["a packaging folder that isn't npm", join("/", "work", "packaging", "brew", "darwin-arm64")],
  ])("still says to reinstall when the package is in %s", (_, folder) => {
    const fake = fakePorts({ platform: "darwin", arch: "arm64", packages: { "@notcho/cli-darwin-arm64": folder } }).ports;
    expect(nativeBinary(fake)).toEqual({
      error: `${join(folder, "bin", "notcho")} is missing: reinstall @notcho/cli with its optional dependencies (not --omit=optional or --no-optional)`,
    });
  });

  it("doesn't say to reinstall in a checkout, whose packaging/npm folders hold no binaries, and names the checkout", () => {
    const checkout = join("/", "Users", "me", "my repos", "notchofw");
    const folder = join(checkout, "packaging", "npm", "darwin-arm64");
    const fake = fakePorts({ platform: "darwin", arch: "arm64", packages: { "@notcho/cli-darwin-arm64": folder } }).ports;
    expect(nativeBinary(fake)).toEqual({ error: `${join(folder, "bin", "notcho")} is missing`, checkout });
  });
});

describe("the platform packages (packaging/npm)", () => {
  const repo = join(import.meta.dirname, "..", "..", "..");
  const read = (path: string) => JSON.parse(readFileSync(join(repo, path), "utf8"));
  const cli = read("packages/cli/package.json");

  it.each(Object.entries(PLATFORM_PACKAGES))(
    "%s has a manifest limited to its platform, and @notcho/cli depends on it optionally",
    (key, name) => {
      const [os, cpu] = key.split("-");
      const manifest = read(`packaging/npm/${key}/package.json`);
      expect(manifest).toMatchObject({ name, version: cli.version, os: [os], cpu: [cpu], files: ["bin"], license: cli.license });
      // The Linux binaries link glibc; a musl system (Alpine) must not pick them.
      expect(manifest.libc).toEqual(os === "linux" ? ["glibc"] : undefined);
      expect(cli.optionalDependencies[name]).toBe("workspace:*");
    },
  );
});
