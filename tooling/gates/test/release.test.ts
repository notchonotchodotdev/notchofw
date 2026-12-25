import { describe, expect, it } from "vitest";
import { loadConfig } from "../src/config.ts";
import { NOTICES, PUBLISHED, runStampRelease, stampManifest } from "../src/release.ts";
import { fakePorts } from "./fakes.ts";

describe("stampManifest", () => {
  it("sets the version and drops private", () => {
    expect(stampManifest({ name: "@notcho/sdk", version: "0.0.0", private: true }, "1.0.0-rc.1")).toEqual({
      name: "@notcho/sdk",
      version: "1.0.0-rc.1",
    });
  });

  it("turns every workspace range into the release version, the way bun pack resolves them", () => {
    const stamped = stampManifest(
      {
        dependencies: { "@notcho/sdk": "workspace:*", fflate: "0.8.4" },
        optionalDependencies: { "@notcho/cli-win32-x64": "workspace:*" },
        peerDependencies: { "@notcho/sdk": "workspace:^", a: "workspace:~", b: "workspace:>=2.0.0" },
        devDependencies: { "@notcho/test": "workspace:*", vitest: "^5.1.2" },
      },
      "1.2.3",
    );
    expect(stamped).toEqual({
      version: "1.2.3",
      dependencies: { "@notcho/sdk": "1.2.3", fflate: "0.8.4" },
      optionalDependencies: { "@notcho/cli-win32-x64": "1.2.3" },
      peerDependencies: { "@notcho/sdk": "^1.2.3", a: "~1.2.3", b: ">=2.0.0" },
      devDependencies: { "@notcho/test": "1.2.3", vitest: "^5.1.2" },
    });
  });

  it("lists the licences and notices among the files a package ships", () => {
    expect(NOTICES).toEqual(["LICENSE-MIT", "LICENSE-APACHE", "THIRD_PARTY_NOTICES"]);
    expect(stampManifest({ files: ["src"] }, "1.0.0")).toEqual({ files: ["src", ...NOTICES], version: "1.0.0" });
    expect(stampManifest({ files: ["src", "THIRD_PARTY_NOTICES"] }, "1.0.0").files).toEqual(["src", ...NOTICES]);
  });

  it("leaves the input alone", () => {
    const manifest = { private: true, dependencies: { a: "workspace:*" } };
    stampManifest(manifest, "1.0.0");
    expect(manifest).toEqual({ private: true, dependencies: { a: "workspace:*" } });
  });
});

describe("runStampRelease", () => {
  const root = "/repo";
  const config = loadConfig("{}");
  const manifests = (extra: Record<string, string> = {}) =>
    Object.fromEntries([
      ...PUBLISHED.map((dir) => [`${root}/${dir}/package.json`, JSON.stringify({ name: dir, private: true, version: "0.0.0" })]),
      ...NOTICES.map((name) => [`${root}/${name}`, `${name} text`]),
      ...Object.entries(extra),
    ]);

  it("stamps every published package, platform packages included, as formatted JSON", () => {
    const fake = fakePorts({ files: manifests() });
    expect(runStampRelease({ root, config, ports: fake.ports }, "1.0.0-rc.1")).toBe(0);
    expect(PUBLISHED).toEqual([
      "packaging/npm/darwin-arm64",
      "packaging/npm/darwin-x64",
      "packaging/npm/linux-arm64",
      "packaging/npm/linux-x64",
      "packaging/npm/win32-x64",
      "packages/sdk",
      "packages/ui",
      "packages/testing",
      "packages/cli",
      "packages/create-notcho-app",
    ]);
    for (const dir of PUBLISHED) {
      expect(fake.ports.readText(`${root}/${dir}/package.json`)).toBe(`{\n  "name": "${dir}",\n  "version": "1.0.0-rc.1"\n}\n`);
    }
    for (const dir of PUBLISHED) {
      for (const name of NOTICES) expect(fake.ports.readText(`${root}/${dir}/${name}`)).toBe(`${name} text`);
    }
    expect(fake.logs).toEqual([`✓ stamped ${PUBLISHED.length} packages with 1.0.0-rc.1`]);
  });

  it.each(["", "v1.0.0", "1.0", "1.0.0-", "1.0.0-rc..1", "01.0.0", "1.0.0 "])("refuses the version %j", (version) => {
    const fake = fakePorts({ files: manifests() });
    expect(runStampRelease({ root, config, ports: fake.ports }, version)).toBe(1);
    expect(fake.logs).toEqual([`✗ ${JSON.stringify(version)} isn't a release version (<major>.<minor>.<patch>[-<prerelease>])`]);
    expect(fake.ports.readText(`${root}/packages/sdk/package.json`)).toContain('"private":true');
  });

  it.each(["1.0.0", "0.0.0-dryrun.12", "10.20.30-rc.1"])("accepts the version %j", (version) => {
    expect(runStampRelease({ root, config, ports: fakePorts({ files: manifests() }).ports }, version)).toBe(0);
  });

  it("fails, writing nothing, when a licence or the notices are missing", () => {
    const files = manifests();
    delete files[`${root}/THIRD_PARTY_NOTICES`];
    const fake = fakePorts({ files });
    expect(runStampRelease({ root, config, ports: fake.ports }, "1.0.0")).toBe(1);
    expect(fake.logs).toEqual([`✗ ${root}/THIRD_PARTY_NOTICES is missing`]);
    expect(fake.ports.readText(`${root}/packages/sdk/package.json`)).toContain('"private":true');
  });

  it("fails, writing nothing, when a published package is missing", () => {
    const files = manifests();
    delete files[`${root}/packages/cli/package.json`];
    const fake = fakePorts({ files });
    expect(runStampRelease({ root, config, ports: fake.ports }, "1.0.0")).toBe(1);
    expect(fake.logs).toEqual([`✗ ${root}/packages/cli/package.json is missing`]);
    expect(fake.ports.readText(`${root}/packages/sdk/package.json`)).toContain('"private":true');
  });
});
