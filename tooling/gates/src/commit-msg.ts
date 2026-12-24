import { resolve } from "node:path";
import type { Context } from "./suites.ts";

/** Conventional Commits types (the Angular set). */
export const TYPES = ["build", "chore", "ci", "docs", "feat", "fix", "perf", "refactor", "revert", "style", "test"];
export const MAX_HEADER = 72;

/** type, optional (scope), optional ! for a breaking change, colon, then the subject after one space. */
const HEADER = /^(?<type>[A-Za-z]+)(?:\([a-z0-9][a-z0-9-]*\))?!?:(?: (?<subject>.*))?$/;
/** Messages git writes itself. */
const GENERATED = /^(?:Merge |Revert "|fixup! |squash! |amend! )/;
/** Co-author trailers and tool footers: every commit is authored by the maintainer alone (CONTRIBUTING.md). */
const ATTRIBUTION = /^\s*(?:co-authored-by|claude-session):|^(?:\s|\p{Extended_Pictographic}|\uFE0F)*generated with\b/iu;

/** Problems with a commit message, or [] if it follows Conventional Commits. Git's comment lines are ignored. */
export function lintCommitMessage(message: string): string[] {
  const lines = message.split(/\r?\n/).filter((line) => !line.startsWith("#"));
  while (lines[0]?.trim() === "") lines.shift();
  const [header, second] = lines;
  if (header === undefined) return ["the message is empty"];
  const errors: string[] = [];
  if (lines.some((line) => ATTRIBUTION.test(line)))
    errors.push("the message carries an attribution line (Co-Authored-By, Claude-Session or Generated with); remove it");
  if (GENERATED.test(header)) return errors;

  const match = HEADER.exec(header);
  if (match === null) errors.push('the first line must be "type(scope)!: subject", e.g. "feat(core): add x"');
  else {
    const { type, subject = "" } = match.groups as { type: string; subject?: string };
    if (!TYPES.includes(type)) errors.push(`unknown type "${type}" (use one of: ${TYPES.join(", ")})`);
    if (subject.trim() === "") errors.push("the subject is empty");
  }
  const length = [...header].length;
  if (length > MAX_HEADER) errors.push(`the first line is ${length} characters (at most ${MAX_HEADER})`);
  if (second !== undefined && second.trim() !== "") errors.push("the second line must be blank");
  return errors;
}

/** The commit-msg hook: lint the message git wrote to `file`. */
export function runCommitMsg(ctx: Context, file: string): number {
  const path = resolve(ctx.ports.cwd, file);
  const message = ctx.ports.readText(path);
  if (message === undefined) {
    ctx.ports.log(`✗ could not read the commit message at ${path}`);
    return 1;
  }
  const errors = lintCommitMessage(message);
  for (const error of errors) ctx.ports.log(`✗ commit message: ${error}`);
  if (errors.length > 0) ctx.ports.log("Commit messages follow Conventional Commits; see CONTRIBUTING.md.");
  return errors.length > 0 ? 1 : 0;
}
