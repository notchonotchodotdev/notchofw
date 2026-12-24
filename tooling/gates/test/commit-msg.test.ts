import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { lintCommitMessage, MAX_HEADER, runCommitMsg, TYPES } from "../src/commit-msg.ts";
import { loadConfig } from "../src/config.ts";
import { fakePorts } from "./fakes.ts";

describe("lintCommitMessage", () => {
  it.each([
    "feat: add the notch",
    "fix(core): keep the frame order",
    "feat!: drop the old manifest",
    "feat(sdk)!: rename useStore",
    "chore: bootstrap monorepo and test/coverage/check gates (T-001)",
  ])("accepts %j", (message) => {
    expect(lintCommitMessage(message)).toEqual([]);
  });

  it("accepts every conventional type", () => {
    expect(TYPES).toEqual(["build", "chore", "ci", "docs", "feat", "fix", "perf", "refactor", "revert", "style", "test"]);
    for (const type of TYPES) expect(lintCommitMessage(`${type}: x`)).toEqual([]);
  });

  it("accepts a body after a blank line", () => {
    expect(lintCommitMessage("feat: x\n\nWhy it changed.\n\nRefs: NOT-5\n")).toEqual([]);
  });

  it("ignores leading blank lines, even with spaces, and a whitespace-only second line", () => {
    expect(lintCommitMessage("  \n\nfeat: x\n   \nbody")).toEqual([]);
  });

  it("only treats git's own prefixes at the start as generated", () => {
    expect(lintCommitMessage("bad Merge stuff")).toHaveLength(1);
  });

  it("ignores git's comment lines and trailing blank lines", () => {
    expect(lintCommitMessage("# Please enter the commit message\nfix: y\n\n# On branch main\n\n")).toEqual([]);
  });

  it.each(["Merge branch 'main' into x", 'Revert "feat: x"', "fixup! feat: x", "squash! feat: x", "amend! feat: x"])(
    "accepts the git-generated message %j",
    (message) => {
      expect(lintCommitMessage(message)).toEqual([]);
    },
  );

  it("rejects an unknown type", () => {
    expect(lintCommitMessage("feature: add x")).toEqual([`unknown type "feature" (use one of: ${TYPES.join(", ")})`]);
  });

  it("rejects an uppercase type", () => {
    expect(lintCommitMessage("Feat: add x")).toEqual([`unknown type "Feat" (use one of: ${TYPES.join(", ")})`]);
  });

  it.each(["feat:", "feat: ", "feat:    ", "feat(core)!:"])("rejects the empty subject in %j", (message) => {
    expect(lintCommitMessage(message)).toEqual(["the subject is empty"]);
  });

  it.each([
    "add the notch",
    "feat add x",
    "feat:add x",
    "feat(): x",
    "feat(Core): x",
    "feat(a b): x",
    "feat!!: x",
    " feat: x",
    "feat(core: x",
  ])("rejects the malformed header %j", (message) => {
    expect(lintCommitMessage(message)).toEqual(['the first line must be "type(scope)!: subject", e.g. "feat(core): add x"']);
  });

  it("allows a header of exactly 72 characters and rejects 73", () => {
    expect(MAX_HEADER).toBe(72);
    const header = (length: number) => `feat: ${"x".repeat(length - "feat: ".length)}`;
    expect(lintCommitMessage(header(72))).toEqual([]);
    expect(lintCommitMessage(header(73))).toEqual(["the first line is 73 characters (at most 72)"]);
  });

  it("counts characters, not UTF-16 units", () => {
    expect(lintCommitMessage(`feat: ${"é".repeat(66)}`)).toEqual([]);
    expect(lintCommitMessage(`feat: ${"🙂".repeat(66)}`)).toEqual([]);
  });

  it("reports every problem at once", () => {
    expect(lintCommitMessage(`nope: ${"x".repeat(80)}\nbody`)).toEqual([
      `unknown type "nope" (use one of: ${TYPES.join(", ")})`,
      "the first line is 86 characters (at most 72)",
      "the second line must be blank",
    ]);
  });

  it("rejects a message with no header", () => {
    expect(lintCommitMessage("")).toEqual(["the message is empty"]);
    expect(lintCommitMessage("# only a comment\n\n")).toEqual(["the message is empty"]);
  });

  it("requires a blank line between header and body", () => {
    expect(lintCommitMessage("feat: x\nbody")).toEqual(["the second line must be blank"]);
  });

  it("handles CRLF line endings", () => {
    expect(lintCommitMessage("feat: x\r\n\r\nbody\r\n")).toEqual([]);
  });

  const attribution = "the message carries an attribution line (Co-Authored-By, Claude-Session or Generated with); remove it";

  it.each([
    "Co-Authored-By: Someone <a@b.c>",
    "co-authored-by: someone",
    "  CO-AUTHORED-BY: x",
    "Claude-Session: https://claude.ai/code/x",
    "claude-session: x",
    "🤖 Generated with [Claude Code](https://claude.com/claude-code)",
    "Generated with a tool",
    "generated WITH x",
    "🤖️ Generated with x",
    "Co-Authored-By: x\r",
  ])("rejects the attribution line %j", (line) => {
    expect(lintCommitMessage(`feat: x\n\nbody\n\n${line}\n`)).toEqual([attribution]);
  });

  it("reports an attribution once, however many lines carry one", () => {
    expect(lintCommitMessage("feat: x\n\nCo-Authored-By: a\nClaude-Session: b\n")).toEqual([attribution]);
  });

  it("rejects an attribution in a git-generated message too", () => {
    expect(lintCommitMessage('Revert "feat: x"\n\nCo-Authored-By: a\n')).toEqual([attribution]);
  });

  it("ignores an attribution in git's comment lines", () => {
    expect(lintCommitMessage("feat: x\n# Co-Authored-By: a\n")).toEqual([]);
  });

  it.each([
    "Mentions Co-Authored-By: in the middle",
    "The file is generated with care",
    "Claude-Sessions: x",
    "Co-Authored: x",
    '  "Generated with" lines are rejected.',
  ])("accepts %j, which is not an attribution line", (line) => {
    expect(lintCommitMessage(`feat: x\n\n${line}\n`)).toEqual([]);
  });
});

describe("runCommitMsg", () => {
  const root = "/repo";
  const config = loadConfig(undefined);

  it("passes a good message file, resolved against the working directory", () => {
    const fake = fakePorts({ cwd: "/repo", files: { [resolve("/repo", ".git/COMMIT_EDITMSG")]: "feat: x\n" } });
    expect(runCommitMsg({ root, config, ports: fake.ports }, ".git/COMMIT_EDITMSG")).toBe(0);
    expect(fake.logs).toEqual([]);
  });

  it("fails a bad message and explains the format", () => {
    const fake = fakePorts({ files: { [resolve("/m")]: "oops\n" } });
    expect(runCommitMsg({ root, config, ports: fake.ports }, "/m")).toBe(1);
    expect(fake.logs).toEqual([
      '✗ commit message: the first line must be "type(scope)!: subject", e.g. "feat(core): add x"',
      "Commit messages follow Conventional Commits; see CONTRIBUTING.md.",
    ]);
  });

  it("fails when the message file is missing", () => {
    const fake = fakePorts();
    expect(runCommitMsg({ root, config, ports: fake.ports }, "/nope")).toBe(1);
    expect(fake.logs).toEqual([`✗ could not read the commit message at ${resolve("/nope")}`]);
  });
});
