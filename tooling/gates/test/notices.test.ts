import { describe, expect, it } from "vitest";
import { loadConfig } from "../src/config.ts";
import {
  cargoPackages,
  classifyLicence,
  collectNotices,
  NOTICES_FILE,
  noticesLinter,
  npmPackages,
  type Package,
  renderNotices,
  SHIPPED_TARGETS,
  swiftPackages,
} from "../src/notices.ts";
import { fakePorts } from "./fakes.ts";

const root = "/repo";
const config = loadConfig(undefined);

describe("classifyLicence", () => {
  it.each([
    "MIT",
    "Apache-2.0",
    "MIT OR Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
    "(MIT OR Apache-2.0) AND Unicode-3.0",
    "MPL-2.0",
    "ISC",
  ])("accepts %j", (expression) => {
    expect(classifyLicence(expression)).toBe("ok");
  });

  it.each(["MIT/Apache-2.0", "MIT / Apache-2.0", "MIT or Apache-2.0"])("reads the legacy alternative %j as OR", (expression) => {
    expect(classifyLicence(expression)).toBe("ok");
  });

  it("accepts a copyleft licence when a permissive alternative exists", () => {
    expect(classifyLicence("MIT OR GPL-3.0-only")).toBe("ok");
    expect(classifyLicence("(GPL-2.0-only OR MIT) AND Apache-2.0")).toBe("ok");
  });

  it.each([
    "GPL-3.0-only",
    "GPL-2.0",
    "GPL-2.0+",
    "AGPL-3.0-or-later",
    "LGPL-2.1-only",
    "gpl-3.0",
    "MIT AND GPL-3.0-only",
    "(MIT OR Apache-2.0) AND LGPL-3.0-only",
    "GPL-2.0-only WITH Classpath-exception-2.0",
    "GPL-3.0-only OR AGPL-3.0-only",
  ])("flags %j as copyleft", (expression) => {
    expect(classifyLicence(expression)).toBe("copyleft");
  });

  it("only treats identifiers that start with GPL, LGPL or AGPL as copyleft", () => {
    expect(classifyLicence("NotGPL-1.0")).toBe("ok");
  });

  it.each(["MIT AND OR", "MIT OR AND", "MIT AND WITH", "MIT AND )", "MIT AND or", "MIT WITH and"])(
    "flags a keyword or bracket where a licence belongs: %j",
    (expression) => {
      expect(classifyLicence(expression)).toBe("invalid");
    },
  );

  it.each(["", "   ", "MIT OR", "AND MIT", "(MIT", "MIT)", "MIT Apache-2.0", "WITH x", "MIT WITH", "MIT WITH (x)", "()"])(
    "flags the malformed expression %j",
    (expression) => {
      expect(classifyLicence(expression)).toBe("invalid");
    },
  );
});

/** cargo metadata output: `deps` maps a package to [dependency, kind] pairs, kind null for a normal dependency. */
function metadata(
  members: string[],
  packages: Record<string, { license?: string | null; license_file?: string | null; kinds?: string[][] }>,
  deps: Record<string, [string, string | null][]>,
) {
  const id = (name: string) => (members.includes(name) ? `path+file:///repo/crates/${name}#0.0.0` : `registry+x#${name}@1.0.0`);
  return JSON.stringify({
    workspace_members: members.map(id),
    packages: Object.entries(packages).map(([name, p]) => ({
      id: id(name),
      name,
      version: "1.0.0",
      license: p.license ?? null,
      license_file: p.license_file ?? null,
      manifest_path: `/reg/${name}/Cargo.toml`,
      targets: (p.kinds ?? [["lib"]]).map((kind) => ({ kind })),
      source: members.includes(name) ? null : "registry+https://github.com/rust-lang/crates.io-index",
    })),
    resolve: {
      nodes: Object.keys(packages).map((name) => ({
        id: id(name),
        deps: (deps[name] ?? []).map(([dep, kind]) => ({ pkg: id(dep), dep_kinds: [{ kind, target: null }] })),
      })),
    },
  });
}

describe("cargoPackages", () => {
  it("follows normal dependencies of workspace members transitively, skipping dev and build ones", () => {
    const meta = metadata(
      ["core", "ffi"],
      { core: {}, ffi: {}, serde: { license: "MIT OR Apache-2.0" }, itoa: { license: "MIT" }, criterion: {}, cc: {}, devonly: {} },
      {
        core: [
          ["serde", null],
          ["criterion", "dev"],
          ["cc", "build"],
        ],
        ffi: [["core", null]],
        serde: [["itoa", null]],
        criterion: [["devonly", null]],
      },
    );
    expect(cargoPackages(meta)).toEqual([
      { name: "itoa", version: "1.0.0", licence: "MIT", dir: "/reg/itoa", source: "crates.io" },
      { name: "serde", version: "1.0.0", licence: "MIT OR Apache-2.0", dir: "/reg/serde", source: "crates.io" },
    ]);
  });

  it("skips proc macros and what only they use: they run at build time and aren't shipped", () => {
    const meta = metadata(
      ["core"],
      {
        core: {},
        derive: { kinds: [["proc-macro"], ["test"]] },
        syn: { license: "MIT" },
        shared: { license: "MIT" },
        serde: { license: "MIT" },
      },
      {
        core: [
          ["derive", null],
          ["serde", null],
        ],
        derive: [
          ["syn", null],
          ["shared", null],
        ],
        serde: [["shared", null]],
      },
    );
    expect(cargoPackages(meta).map((p) => p.name)).toEqual(["serde", "shared"]);
  });

  it("keeps a dependency that is both normal and dev", () => {
    const meta = JSON.parse(metadata(["core"], { core: {}, a: { license: "MIT" } }, { core: [["a", null]] }));
    meta.resolve.nodes[0].deps[0].dep_kinds.unshift({ kind: "dev", target: null });
    expect(cargoPackages(JSON.stringify(meta)).map((p) => p.name)).toEqual(["a"]);
  });

  it("reports a licence file in place of a missing licence field, and nothing when both are missing", () => {
    const meta = metadata(
      ["core"],
      { core: {}, a: { license_file: "LICENSE.txt" }, b: {} },
      {
        core: [
          ["a", null],
          ["b", null],
        ],
      },
    );
    expect(cargoPackages(meta).map((p) => p.licence)).toEqual(["SEE LICENSE IN LICENSE.txt", undefined]);
  });

  it.each([
    ["not JSON", "{"],
    ["no workspace members", '{"packages":[],"resolve":{"nodes":[]}}'],
    ["no resolve graph", '{"workspace_members":[],"packages":[],"resolve":null}'],
    ["a node without deps", '{"workspace_members":["a"],"packages":[],"resolve":{"nodes":[{"id":"a"}]}}'],
  ])("rejects malformed metadata: %s", (_name, text) => {
    expect(() => cargoPackages(text)).toThrow("cargo metadata output is malformed");
  });
});

describe("npmPackages", () => {
  const pkg = (fields: Record<string, unknown>) => JSON.stringify(fields);

  it("follows runtime dependencies of the root and its workspaces through Bun's symlinked layout", () => {
    const store = `${root}/node_modules/.bun/a@1.0.0/node_modules`;
    const fake = fakePorts({
      files: {
        [`${root}/package.json`]: pkg({ workspaces: ["tooling/*"], devDependencies: { vitest: "1" } }),
        [`${root}/tooling/x/package.json`]: pkg({ name: "@notcho/x", dependencies: { a: "1", "@notcho/y": "workspace:*" } }),
        [`${root}/tooling/y/package.json`]: pkg({ name: "@notcho/y" }),
        [`${root}/tooling/readme.md`]: "",
        [`${store}/a/package.json`]: pkg({ name: "a", version: "1.0.0", license: "MIT", dependencies: { b: "2" } }),
        [`${store}/b/package.json`]: pkg({ name: "b", version: "2.0.0", license: { type: "ISC" } }),
        [`${root}/node_modules/vitest/package.json`]: pkg({ name: "vitest", version: "1.0.0", license: "MIT" }),
      },
      dirs: { [`${root}/tooling`]: ["x", "y", "readme.md"] },
      links: {
        [`${root}/node_modules/a`]: `${store}/a`,
        [`${root}/tooling/x/node_modules/a`]: `${store}/a`,
        [`${root}/tooling/x/node_modules/@notcho/y`]: `${root}/tooling/y`,
      },
    });
    fake.files.set(`${root}/tooling/x/node_modules/a/package.json`, "");
    fake.files.set(`${root}/tooling/x/node_modules/@notcho/y/package.json`, "");
    expect(npmPackages({ root, config, ports: fake.ports })).toEqual({
      packages: [
        { name: "a", version: "1.0.0", licence: "MIT", dir: `${store}/a`, source: "npm" },
        { name: "b", version: "2.0.0", licence: "ISC", dir: `${store}/b`, source: "npm" },
      ],
      problems: [],
    });
  });

  it("reads the legacy licenses array and treats an empty licence as missing", () => {
    const fake = fakePorts({
      files: {
        [`${root}/package.json`]: pkg({ dependencies: { a: "1", b: "1", c: "1", d: "1", e: "1", f: "1", g: "1" } }),
        [`${root}/node_modules/a/package.json`]: pkg({ name: "a", version: "1", licenses: [{ type: "MIT" }, { type: "Apache-2.0" }] }),
        [`${root}/node_modules/b/package.json`]: pkg({ name: "b", version: "1", license: "" }),
        [`${root}/node_modules/c/package.json`]: pkg({ name: "c", version: "1", licenses: [{}] }),
        [`${root}/node_modules/d/package.json`]: pkg({ name: "d", version: "1", licenses: [] }),
        [`${root}/node_modules/e/package.json`]: pkg({ name: "e", version: "1", licenses: ["MIT"] }),
        [`${root}/node_modules/f/package.json`]: pkg({ name: "f", version: "1", license: { name: "MIT" }, licenses: [{ type: "ISC" }] }),
        [`${root}/node_modules/g/package.json`]: pkg({ name: "g", version: "1", licenses: [{ type: "MIT" }, {}] }),
      },
    });
    expect(npmPackages({ root, config, ports: fake.ports }).packages.map((p) => p.licence)).toEqual([
      "MIT OR Apache-2.0",
      undefined,
      undefined,
      undefined,
      undefined,
      "ISC",
      undefined,
    ]);
  });

  it("finds a dependency in an ancestor's node_modules", () => {
    const fake = fakePorts({
      files: {
        [`${root}/package.json`]: pkg({ workspaces: ["packages/*"] }),
        [`${root}/packages/p/package.json`]: pkg({ dependencies: { a: "1" } }),
        [`${root}/node_modules/a/package.json`]: pkg({ name: "a", version: "1", license: "MIT" }),
      },
      dirs: { [`${root}/packages`]: ["p"] },
    });
    expect(npmPackages({ root, config, ports: fake.ports }).packages.map((p) => p.name)).toEqual(["a"]);
  });

  it("reports a dependency that is not installed, and a missing or malformed package.json", () => {
    const fake = fakePorts({
      files: {
        [`${root}/package.json`]: pkg({ workspaces: ["packages/*"], dependencies: { gone: "1" } }),
        [`${root}/packages/p/package.json`]: "{",
      },
      dirs: { [`${root}/packages`]: ["p"] },
    });
    expect(npmPackages({ root, config, ports: fake.ports }).problems).toEqual([
      "gone (needed by package.json) is not installed; run `bun install`",
      "packages/p/package.json is not a valid package.json",
    ]);
  });

  it("reports a broken dependency manifest outside the root by its full path, and skips it", () => {
    const fake = fakePorts({
      files: { [`${root}/package.json`]: pkg({ dependencies: { a: "1" } }), "/node_modules/a/package.json": "{" },
    });
    expect(npmPackages({ root, config, ports: fake.ports })).toEqual({
      packages: [],
      problems: ["/node_modules/a/package.json is not a valid package.json"],
    });
  });

  it("reports an invalid root or workspace package.json once each, in workspace order", () => {
    const fake = fakePorts({
      files: { [`${root}/package.json`]: "{", [`${root}/w/b/package.json`]: "[]", [`${root}/w/a/package.json`]: "null" },
      dirs: { [`${root}/w`]: ["b", "a"] },
    });
    expect(npmPackages({ root, config, ports: fake.ports }).problems).toEqual(["package.json is not a valid package.json"]);
    fake.files.set(`${root}/package.json`, pkg({ workspaces: ["w/*"] }));
    expect(npmPackages({ root, config, ports: fake.ports }).problems).toEqual([
      "w/a/package.json is not a valid package.json",
      "w/b/package.json is not a valid package.json",
    ]);
  });

  it("has nothing to do without a root package.json", () => {
    expect(npmPackages({ root, config, ports: fakePorts().ports })).toEqual({ packages: [], problems: [] });
  });

  it("reads a literal workspace path and ignores entries that aren't strings", () => {
    const fake = fakePorts({
      files: {
        [`${root}/package.json`]: pkg({ workspaces: ["apps/one", 3] }),
        [`${root}/apps/one/package.json`]: pkg({ dependencies: { gone: "1" } }),
      },
    });
    expect(npmPackages({ root, config, ports: fake.ports }).problems).toEqual([
      "gone (needed by apps/one/package.json) is not installed; run `bun install`",
    ]);
  });
});

describe("swiftPackages", () => {
  const spec = `name: notcho
packages:
  NotchoHostKit:
    path: NotchoHostKit
  Sparkle:
    url: https://github.com/sparkle-project/Sparkle
    exactVersion: 2.11.1
  Other-Kit:
    url: https://example.com/other
    exactVersion: "1.0.0"
targets: {}
`;

  it("lists the app's remote Swift packages at the versions project.yml pins, each with its vendored licence", () => {
    const fake = fakePorts({
      files: {
        [`${root}/hosts/macos/project.yml`]: spec,
        [`${root}/hosts/macos/licences/Sparkle/SPDX`]: "MIT AND BSD-2-Clause AND Zlib\n",
      },
    });
    expect(swiftPackages({ root, config, ports: fake.ports })).toEqual([
      {
        name: "Sparkle",
        version: "2.11.1",
        licence: "MIT AND BSD-2-Clause AND Zlib",
        dir: `${root}/hosts/macos/licences/Sparkle`,
        source: "swiftpm",
      },
      { name: "Other-Kit", version: "1.0.0", licence: undefined, dir: `${root}/hosts/macos/licences/Other-Kit`, source: "swiftpm" },
    ]);
  });

  it("has none without the app's project.yml", () => {
    expect(swiftPackages({ root, config, ports: fakePorts().ports })).toEqual([]);
  });
});

describe("renderNotices", () => {
  const a: Package = { name: "a", version: "1.0.0", licence: "MIT", dir: "/d/a", source: "npm" };
  const b: Package = { name: "b", version: "2.0.0", licence: "Apache-2.0 OR MIT", dir: "/d/b", source: "crates.io" };

  it("says when nothing is distributed", () => {
    expect(renderNotices([], fakePorts().ports)).toBe(
      [
        "THIRD-PARTY SOFTWARE NOTICES",
        "",
        "notcho distributes the third-party software below, each under the licence shown.",
        "Generated from the Cargo and npm dependency trees and the app's Swift packages by `bun run format`; don't edit it by hand.",
        "Development-only tools (test runners, linters, benchmarks) are not distributed and are not listed.",
        "",
        "No third-party software is distributed yet.",
        "",
      ].join("\n"),
    );
  });

  it("lists packages by name with their licence texts, normalised to LF", () => {
    const fake = fakePorts({
      files: {
        "/d/b/LICENSE-MIT": "MIT text\r\n\r\n",
        "/d/b/LICENSE-APACHE": "Apache text",
        "/d/b/README.md": "no",
        "/d/a/LICENSE": "A text\n",
      },
      dirs: { "/d/b": ["README.md", "LICENSE-MIT", "LICENSE-APACHE", "LICENSES", "NOTLICENSE"], "/d/a": ["LICENSE"] },
    });
    const text = renderNotices([b, a], fake.ports);
    const body = text.slice(text.indexOf("=".repeat(80)));
    expect(body).toBe(
      [
        "=".repeat(80),
        "a 1.0.0 (npm)",
        "Licence: MIT",
        "",
        "--- LICENSE ---",
        "A text",
        "",
        "=".repeat(80),
        "b 2.0.0 (crates.io)",
        "Licence: Apache-2.0 OR MIT",
        "",
        "--- LICENSE-APACHE ---",
        "Apache text",
        "",
        "--- LICENSE-MIT ---",
        "MIT text",
        "",
      ].join("\n"),
    );
  });

  it("orders packages of one name by version, then source", () => {
    const text = renderNotices([{ ...a, version: "2.0.0" }, { ...a, source: "crates.io" }, a], fakePorts().ports);
    expect(text.match(/^a .*$/gm)).toEqual(["a 1.0.0 (crates.io)", "a 1.0.0 (npm)", "a 2.0.0 (npm)"]);
  });

  it("renders a licence file that vanished after listing as empty", () => {
    expect(renderNotices([a], fakePorts({ dirs: { "/d/a": ["LICENSE"] } }).ports)).toContain("--- LICENSE ---\n\n");
  });

  it("notes a package that ships no licence file", () => {
    expect(renderNotices([a], fakePorts().ports)).toContain(
      "Licence: MIT\n\n(The package ships no licence file; see the licence above.)\n",
    );
  });

  it("lists a package once even if two trees bring it in", () => {
    expect(renderNotices([a, { ...a }], fakePorts().ports).match(/^a 1\.0\.0/gm)).toHaveLength(1);
  });
});

describe("collectNotices", () => {
  const meta = (license: string | null) => metadata(["core"], { core: {}, dep: { license } }, { core: [["dep", null]] });
  const ctx = (license: string | null, extra: Record<string, unknown> = {}) => {
    const fake = fakePorts({ files: { [`${root}/Cargo.toml`]: "" } });
    fake.on((c) => c.command === "cargo", { code: 0, stdout: meta(license) });
    return { fake, ctx: { root, config: { ...config, ...extra }, ports: fake.ports } };
  };

  it("runs cargo metadata, captured, with the lockfile enforced, for each platform notcho ships on", () => {
    const { fake, ctx: c } = ctx("MIT");
    expect(collectNotices(c).problems).toEqual([]);
    expect(SHIPPED_TARGETS).toEqual([
      "aarch64-apple-darwin",
      "x86_64-apple-darwin",
      "x86_64-pc-windows-msvc",
      "x86_64-unknown-linux-gnu",
      "aarch64-unknown-linux-gnu",
    ]);
    expect(fake.calls).toEqual(
      SHIPPED_TARGETS.map((target) => ({
        command: "cargo",
        args: ["metadata", "--format-version", "1", "--locked", "--filter-platform", target],
        cwd: root,
        capture: true,
      })),
    );
  });

  it("lists a package once and checks it once, whichever platforms bring it in", () => {
    const fake = fakePorts({ files: { [`${root}/Cargo.toml`]: "" } });
    fake.on((call) => call.args.includes("x86_64-pc-windows-msvc"), {
      code: 0,
      stdout: metadata(["core"], { core: {}, win: {} }, { core: [["win", null]] }),
    });
    fake.on(() => true, { code: 0, stdout: metadata(["core"], { core: {}, dep: {} }, { core: [["dep", null]] }) });
    const { text, problems } = collectNotices({ root, config, ports: fake.ports });
    expect(problems).toEqual(["dep 1.0.0 (crates.io) has no licence field", "win 1.0.0 (crates.io) has no licence field"]);
    expect(text.match(/^(dep|win) 1\.0\.0/gm)).toEqual(["dep 1.0.0", "win 1.0.0"]);
  });

  it("fails a dependency with no licence", () => {
    expect(collectNotices(ctx(null).ctx).problems).toEqual(["dep 1.0.0 (crates.io) has no licence field"]);
  });

  it("fails a copyleft dependency unless it is allowlisted", () => {
    expect(collectNotices(ctx("GPL-3.0-only").ctx).problems).toEqual([
      'dep 1.0.0 (crates.io) is under a copyleft licence (GPL-3.0-only); add it to "copyleftAllowed" in gates.config.json with a reason if that is intended',
    ]);
    expect(collectNotices(ctx("GPL-3.0-only", { copyleftAllowed: { dep: "Used as a separate process." } }).ctx).problems).toEqual([]);
  });

  it("fails an unreadable licence expression", () => {
    expect(collectNotices(ctx("MIT OR").ctx).problems).toEqual(['dep 1.0.0 (crates.io) has an unreadable licence expression "MIT OR"']);
  });

  it("fails when cargo metadata fails or prints garbage", () => {
    const fake = fakePorts({ files: { [`${root}/Cargo.toml`]: "" } });
    fake.on(() => true, { code: 101, stdout: "" });
    expect(collectNotices({ root, config, ports: fake.ports }).problems).toEqual(["cargo metadata failed (exit 101)"]);
    expect(fake.calls).toHaveLength(1);
    const garbage = fakePorts({ files: { [`${root}/Cargo.toml`]: "" } });
    garbage.on(() => true, { code: 0, stdout: "{" });
    expect(collectNotices({ root, config, ports: garbage.ports }).problems).toEqual(["cargo metadata output is malformed"]);
    expect(garbage.calls).toHaveLength(1);
  });

  it("checks npm packages' licences too", () => {
    const fake = fakePorts({
      files: {
        [`${root}/package.json`]: JSON.stringify({ dependencies: { a: "1" } }),
        [`${root}/node_modules/a/package.json`]: '{"version":"1.0.0"}',
      },
    });
    expect(collectNotices({ root, config, ports: fake.ports }).problems).toEqual(["a 1.0.0 (npm) has no licence field"]);
  });

  it("skips Cargo without a Cargo.toml and includes npm problems", () => {
    const fake = fakePorts({ files: { [`${root}/package.json`]: JSON.stringify({ dependencies: { gone: "1" } }) } });
    expect(collectNotices({ root, config, ports: fake.ports })).toEqual({
      text: renderNotices([], fake.ports),
      problems: ["gone (needed by package.json) is not installed; run `bun install`"],
    });
    expect(fake.calls).toEqual([]);
  });

  it("checks the app's Swift packages' licences too", () => {
    const fake = fakePorts({
      files: { [`${root}/hosts/macos/project.yml`]: "packages:\n  Sparkle:\n    url: https://x\n    exactVersion: 2.0.0\n" },
    });
    expect(collectNotices({ root, config, ports: fake.ports }).problems).toEqual(["Sparkle 2.0.0 (swiftpm) has no licence field"]);
  });

  it("lets unexpected errors through", () => {
    const { ctx: c } = ctx("MIT");
    c.ports.readText = () => {
      throw new TypeError("bug");
    };
    c.ports.exists = () => true;
    expect(() => collectNotices(c)).toThrow(TypeError);
  });
});

describe("noticesLinter", () => {
  const setup = (notices?: string) => {
    const fake = fakePorts({
      files: { [`${root}/package.json`]: "{}", ...(notices === undefined ? {} : { [`${root}/${NOTICES_FILE}`]: notices }) },
    });
    return { fake, ctx: { root, config, ports: fake.ports } };
  };
  const runSteps = (steps: ReturnType<typeof noticesLinter.check>, c: ReturnType<typeof setup>["ctx"]) =>
    steps.map((step) => (typeof step === "function" ? step(c) : "command"));

  it("matches dependency manifests, lockfiles, its own output and the gates config", () => {
    for (const path of [
      "Cargo.toml",
      "crates/a/Cargo.toml",
      "Cargo.lock",
      "package.json",
      "tooling/gates/package.json",
      "bun.lock",
      NOTICES_FILE,
      "gates.config.json",
      "hosts/macos/project.yml",
      "hosts/macos/licences/Sparkle/SPDX",
    ]) {
      expect(noticesLinter.matches(path)).toBe(true);
    }
    for (const path of [
      "src/a.ts",
      "xCargo.toml",
      "my-package.json",
      "package.json.bak",
      "Cargo.toml.orig",
      "bun.lockb.md",
      `${NOTICES_FILE}.md`,
      "docs/THIRD_PARTY_NOTICES",
    ]) {
      expect(noticesLinter.matches(path)).toBe(false);
    }
  });

  it("applies when there is a Cargo or npm manifest", () => {
    expect(noticesLinter.skipReason(setup().ctx)).toBeNull();
    const cargoOnly = fakePorts({ files: { [`${root}/Cargo.toml`]: "" } });
    expect(noticesLinter.skipReason({ root, config, ports: cargoOnly.ports })).toBeNull();
    expect(noticesLinter.skipReason({ root, config, ports: fakePorts().ports })).toBe("no Cargo.toml or package.json");
  });

  it("passes when the committed notices are current, whether checking all files or staged ones", () => {
    const { fake, ctx: c } = setup(renderNotices([], fakePorts().ports));
    expect(runSteps(noticesLinter.check(c), c)).toEqual([true]);
    expect(runSteps(noticesLinter.check(c, ["bun.lock"]), c)).toEqual([true]);
    expect(fake.logs).toEqual([]);
  });

  it("fails on stale or missing notices", () => {
    for (const notices of ["old\n", undefined]) {
      const { fake, ctx: c } = setup(notices);
      expect(runSteps(noticesLinter.check(c), c)).toEqual([false]);
      expect(fake.logs).toEqual([`✗ ${NOTICES_FILE} is out of date; run \`bun run format\``]);
    }
  });

  it("fails on licence problems even when the notices are current", () => {
    const fake = fakePorts({ files: { [`${root}/package.json`]: JSON.stringify({ dependencies: { gone: "1" } }) } });
    const c = { root, config, ports: fake.ports };
    fake.files.set(`${root}/${NOTICES_FILE}`, renderNotices([], fake.ports));
    expect(runSteps(noticesLinter.check(c), c)).toEqual([false]);
    expect(fake.logs).toEqual(["✗ gone (needed by package.json) is not installed; run `bun install`"]);
  });

  it("writes the notices on fix, but not when a licence problem needs a person", () => {
    const { fake, ctx: c } = setup("old\n");
    expect(runSteps(noticesLinter.fix(c), c)).toEqual([true]);
    expect(fake.files.get(`${root}/${NOTICES_FILE}`)).toBe(renderNotices([], fake.ports));

    const bad = fakePorts({
      files: { [`${root}/package.json`]: JSON.stringify({ dependencies: { gone: "1" } }), [`${root}/${NOTICES_FILE}`]: "old\n" },
    });
    const b = { root, config, ports: bad.ports };
    expect(runSteps(noticesLinter.fix(b), b)).toEqual([false]);
    expect(bad.files.get(`${root}/${NOTICES_FILE}`)).toBe("old\n");
    expect(bad.logs).toEqual(["✗ gone (needed by package.json) is not installed; run `bun install`"]);
  });
});
