import { describe, expect, it } from "vitest";
import { changelog, runChangelog } from "../src/changelog.ts";
import { loadConfig } from "../src/config.ts";
import { fakePorts } from "./fakes.ts";

describe("changelog", () => {
  it("groups features, fixes and performance work by type, keeping each commit's order and scope", () => {
    const messages = [
      "feat(cli): add notcho pack (T-1)",
      "fix: keep the frame order",
      "docs: explain the manifest",
      "feat: show alerts",
      "perf(core): reuse the buffer",
      "chore(deps): bump vitest",
      "fix(sdk)!: rename useStore",
    ];
    expect(changelog("1.0.0", messages)).toBe(
      [
        "## notcho 1.0.0",
        "",
        "### Breaking changes",
        "",
        "- **sdk:** rename useStore",
        "",
        "### Features",
        "",
        "- **cli:** add notcho pack (T-1)",
        "- show alerts",
        "",
        "### Fixes",
        "",
        "- keep the frame order",
        "",
        "### Performance",
        "",
        "- **core:** reuse the buffer",
        "",
      ].join("\n"),
    );
  });

  it.each(["BREAKING CHANGE: the manifest is v2", "BREAKING-CHANGE: the manifest is v2"])("treats a %j footer as breaking", (footer) => {
    expect(changelog("2.0.0", [`refactor(core): split the reader\n\nWhy.\n\n${footer}\n`])).toBe(
      "## notcho 2.0.0\n\n### Breaking changes\n\n- **core:** split the reader\n",
    );
  });

  it("says so when nothing user-facing changed, skipping what isn't a conventional header", () => {
    expect(changelog("1.0.1", ["chore: tidy", "Merge branch 'main'", "", "feat:missing space"])).toBe(
      "## notcho 1.0.1\n\nNo user-facing changes.\n",
    );
  });
});

describe("runChangelog", () => {
  const config = loadConfig("{}");

  it("logs the commits since the previous v* tag, oldest first", () => {
    const fake = fakePorts();
    fake.on((call) => call.args[0] === "describe", { code: 0, stdout: "v0.9.0\n" });
    fake.on((call) => call.args[0] === "log", { code: 0, stdout: "feat: newer\n\n\0\nfix: b\n\nbody\n\0\nfeat: older\n\0" });
    expect(runChangelog({ root: "/repo", config, ports: fake.ports }, "1.0.0")).toBe(0);
    expect(fake.calls.map(({ command, args, cwd, capture }) => [command, args, cwd, capture])).toEqual([
      ["git", ["describe", "--tags", "--abbrev=0", "--match", "v*", "HEAD^"], "/repo", true],
      ["git", ["log", "--format=%B%x00", "v0.9.0..HEAD"], "/repo", true],
    ]);
    expect(fake.logs).toEqual(["## notcho 1.0.0\n\n### Features\n\n- older\n- newer\n\n### Fixes\n\n- b\n"]);
  });

  it("takes the whole history before the first release", () => {
    const fake = fakePorts();
    fake.on((call) => call.args[0] === "describe", { code: 128, stdout: "" });
    expect(runChangelog({ root: "/repo", config, ports: fake.ports }, "1.0.0")).toBe(0);
    expect(fake.calls[1]?.args).toEqual(["log", "--format=%B%x00", "HEAD"]);
    expect(fake.logs).toEqual(["## notcho 1.0.0\n\nNo user-facing changes.\n"]);
  });

  it("fails when git log fails", () => {
    const fake = fakePorts();
    fake.on((call) => call.args[0] === "log", { code: 128, stdout: "" });
    expect(runChangelog({ root: "/repo", config, ports: fake.ports }, "1.0.0")).toBe(1);
    expect(fake.logs).toEqual(["✗ git log failed (exit 128)"]);
  });
});
