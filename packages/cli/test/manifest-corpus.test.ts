import { describe, expect, it } from "vitest";
import corpus from "../../../crates/notcho-protocol/tests/fixtures/manifest-corpus.json" with { type: "json" };
import { checkManifest } from "../src/manifest.ts";

// The conformance corpus Manifest::parse also runs (crates/notcho-protocol/tests/manifest_corpus.rs);
// its `$comment` explains the case format.

interface Case {
  name: string;
  with?: Record<string, unknown>;
  without?: string[];
  manifest?: unknown;
  text?: string;
  refuse?: { field: string; message?: string };
  warnings?: string[];
}

function text(c: Case): string {
  if (c.text !== undefined) return c.text;
  if ("manifest" in c) return JSON.stringify(c.manifest);
  const manifest: Record<string, unknown> = { ...corpus.base, ...c.with };
  for (const field of c.without ?? []) delete manifest[field];
  return JSON.stringify(manifest);
}

/** The CLI's message about `field`: `field: message`, or the message alone when it starts with the field's name. */
const about = (field: string, message: string) =>
  field === "notcho.json" || message.startsWith(`${field} `) ? message : `${field}: ${message}`;
/** Whether a CLI message is about `field`: it starts with the field's name; messages about the whole file don't. */
const isAbout = (field: string, message: string) =>
  field === "notcho.json" ? !/^[$\w.]+: /.test(message) : message.startsWith(`${field}: `) || message.startsWith(`${field} `);
/** The host names list items by index (`permissions[0]`); the CLI names the list. */
const withoutIndex = (field: string) => field.replaceAll(/\[\d+\]/g, "");

describe("notcho validate agrees with Manifest::parse on the shared corpus (spec §12.2)", () => {
  it.each((corpus.cases as Case[]).map((c) => [c.name, c] as const))("%s", (_, c) => {
    const findings = checkManifest(text(c)).findings;
    const errors = findings.filter((f) => f.level === "error").map((f) => f.message);
    const refusal = c.refuse;
    if (refusal === undefined) {
      expect(errors).toEqual([]);
      expect(findings.map((f) => f.message).sort()).toEqual([...(c.warnings ?? [])].sort());
      return;
    }
    expect(errors).toHaveLength(1);
    const [error] = errors as [string];
    expect(isAbout(withoutIndex(refusal.field), error), error).toBe(true);
    const message = c.refuse?.message;
    if (message !== undefined) expect(error).toBe(about(withoutIndex(refusal.field), message));
  });
});
