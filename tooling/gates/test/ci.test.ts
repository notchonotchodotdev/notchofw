import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { classifyChanges, requiredJobsFailed, runCiChanges, runCiOk } from "../src/ci.ts";
import { loadConfig } from "../src/config.ts";
import { fakePorts } from "./fakes.ts";

const config = loadConfig(undefined);
const root = "/repo";

describe("classifyChanges", () => {
  it.each([
    [["docs/guide/start.md"], false],
    [["docs/images/notch.png"], false],
    [["README.md", "CONTRIBUTING.md"], false],
    [[], false],
    [["coverage-allowlist.md"], true],
    [["docs/a.md", "coverage-allowlist.md"], true],
    [["packages/sdk/README.md"], true],
    [["docs"], true],
    [["spec.mdx"], true],
    [["docs/a.md", "crates/notcho-core/src/lib.rs"], true],
  ])("%j touches code: %s", (files, code) => {
    expect(classifyChanges(files).code).toBe(code);
  });

  it.each([
    [["crates/notcho-core/src/lib.rs"], true],
    [["packaging/npm/linux-x64/package.json"], true],
    [["Cargo.toml"], true],
    [["Cargo.lock"], true],
    [["rust-toolchain.toml"], true],
    [[".github/workflows/ci.yml"], true],
    [["packages/sdk/src/index.ts"], false],
    [["fuzz/Cargo.toml"], false],
    [["Cargo.toml.bak"], false],
    [["xcrates/a.rs"], false],
    [[".github/dependabot.yml"], false],
    [["docs/a.md"], false],
  ])("%j touches the native binaries: %s", (files, native) => {
    expect(classifyChanges(files).native).toBe(native);
  });
});

describe("requiredJobsFailed", () => {
  const job = (result: string) => ({ result, outputs: {} });

  it("passes when every job passed or was skipped", () => {
    expect(requiredJobsFailed({ changes: job("success"), gates: job("success"), bench: job("skipped") })).toEqual([]);
  });

  it.each(["failure", "cancelled", "skipped"])("fails when changes is %s, whatever the rest did", (result) => {
    expect(requiredJobsFailed({ changes: job(result), gates: job("skipped") })).toEqual([`changes: ${result}`]);
  });

  it("fails when changes is missing", () => {
    expect(requiredJobsFailed({ gates: job("success") })).toEqual(["changes: missing"]);
  });

  it.each(["failure", "cancelled", "neutral"])("fails a job that ended %s", (result) => {
    expect(requiredJobsFailed({ changes: job("success"), gates: job(result), bench: job("success") })).toEqual([`gates: ${result}`]);
  });

  it("lists every failed job", () => {
    expect(requiredJobsFailed({ changes: job("success"), gates: job("failure"), bench: job("cancelled") })).toEqual([
      "gates: failure",
      "bench: cancelled",
    ]);
  });

  it.each([
    null,
    [],
    "x",
    1,
    { changes: "success" },
    { changes: job("success"), gates: {} },
    { changes: job("success"), gates: { result: 1 } },
  ])("fails malformed needs %j", (needs) => {
    expect(requiredJobsFailed(needs)).not.toEqual([]);
  });
});

describe("runCiChanges", () => {
  it("prints the flags as GITHUB_OUTPUT lines, ignoring blank lines and CRLF", () => {
    const fake = fakePorts({ cwd: "/work", files: { [resolve("/work", "files")]: "docs/a.md\r\ncrates/x.rs\r\n\n" } });
    expect(runCiChanges({ root, config, ports: fake.ports }, "files")).toBe(0);
    expect(fake.logs).toEqual(["code=true", "native=true"]);
  });

  it("treats an empty list as docs only", () => {
    const fake = fakePorts({ files: { [resolve("/files")]: "" } });
    expect(runCiChanges({ root, config, ports: fake.ports }, "/files")).toBe(0);
    expect(fake.logs).toEqual(["code=false", "native=false"]);
  });

  it("fails when the list is missing", () => {
    const fake = fakePorts();
    expect(runCiChanges({ root, config, ports: fake.ports }, "/nope")).toBe(1);
    expect(fake.logs).toEqual([`✗ could not read the changed files at ${resolve("/nope")}`]);
  });
});

describe("runCiOk", () => {
  const run = (text?: string) => {
    const fake = fakePorts({ cwd: "/work", files: text === undefined ? {} : { [resolve("/work", "needs.json")]: text } });
    return { code: runCiOk({ root, config, ports: fake.ports }, "needs.json"), logs: fake.logs };
  };

  it("passes when the required jobs passed or were skipped", () => {
    expect(run('{"changes":{"result":"success"},"gates":{"result":"skipped"}}')).toEqual({
      code: 0,
      logs: ["✓ every required job passed or was skipped by path"],
    });
  });

  it("fails and names each job that didn't", () => {
    expect(run('{"changes":{"result":"success"},"gates":{"result":"failure"}}')).toEqual({ code: 1, logs: ["✗ gates: failure"] });
  });

  it("fails on needs that aren't JSON", () => {
    expect(run("{").code).toBe(1);
  });

  it("fails when the needs file is missing", () => {
    expect(run()).toEqual({ code: 1, logs: [`✗ could not read the jobs' results at ${resolve("/work", "needs.json")}`] });
  });
});
