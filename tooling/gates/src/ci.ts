import { resolve } from "node:path";
import { isObject, parseJson } from "./json.ts";
import type { Context } from "./suites.ts";

/** Docs: anything under docs/, and top-level Markdown except coverage-allowlist.md, which the check reads. */
const DOCS = /^(?:docs\/.*|[^/]+\.md)$/;
const READ_BY_CHECK = "coverage-allowlist.md";
/** What goes into the native notcho binaries (spec §18), and the workflows that build them. */
const NATIVE = /^(?:crates\/|packaging\/|Cargo\.(?:toml|lock)$|rust-toolchain\.toml$|\.github\/workflows\/)/;

/**
 * What a pull request's changed files can affect (ADR 0017). Conservative: `code` is false only when
 * every file is docs, so jobs a docs-only change can't affect are skipped.
 */
export function classifyChanges(files: readonly string[]): { code: boolean; native: boolean } {
  return {
    code: files.some((file) => file === READ_BY_CHECK || !DOCS.test(file)),
    native: files.some((file) => NATIVE.test(file)),
  };
}

/**
 * The jobs `ci-ok` needs that didn't pass, as "name: result"; [] when it passes. `changes` must have
 * succeeded (its dependents are skipped otherwise); every other job passed or was skipped by path.
 * Takes GitHub's `toJSON(needs)`.
 */
export function requiredJobsFailed(needs: unknown): string[] {
  if (!isObject(needs)) return ["the jobs' results are not a JSON object"];
  const failed: string[] = [];
  if (!("changes" in needs)) failed.push("changes: missing");
  for (const [name, job] of Object.entries(needs)) {
    const result = isObject(job) && typeof job.result === "string" ? job.result : "malformed";
    const passed = result === "success" || (result === "skipped" && name !== "changes");
    if (!passed) failed.push(`${name}: ${result}`);
  }
  return failed;
}

/** CI's `changes` job: classify the changed files listed in `file`, one per line, as GITHUB_OUTPUT lines. */
export function runCiChanges(ctx: Context, file: string): number {
  const path = resolve(ctx.ports.cwd, file);
  const text = ctx.ports.readText(path);
  if (text === undefined) {
    ctx.ports.log(`✗ could not read the changed files at ${path}`);
    return 1;
  }
  const { code, native } = classifyChanges(text.split(/\r?\n/).filter((line) => line !== ""));
  ctx.ports.log(`code=${code}`);
  ctx.ports.log(`native=${native}`);
  return 0;
}

/** CI's `ci-ok` job: fail unless every job it needs, as saved in `file`, passed or was skipped by path. */
export function runCiOk(ctx: Context, file: string): number {
  const path = resolve(ctx.ports.cwd, file);
  const text = ctx.ports.readText(path);
  if (text === undefined) {
    ctx.ports.log(`✗ could not read the jobs' results at ${path}`);
    return 1;
  }
  const failed = requiredJobsFailed(parseJson(text));
  for (const job of failed) ctx.ports.log(`✗ ${job}`);
  if (failed.length === 0) ctx.ports.log("✓ every required job passed or was skipped by path");
  return failed.length > 0 ? 1 : 0;
}
