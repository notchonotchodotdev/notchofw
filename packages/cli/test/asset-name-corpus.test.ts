import { describe, expect, it } from "vitest";
import corpus from "../../../crates/notcho-protocol/tests/fixtures/asset-name-corpus.json" with { type: "json" };
import { exclusionReason } from "../src/pack.ts";

// The asset-name corpus, shared with the core's package reader: see its `$comment`.
describe("asset names agree with the core's package rule (spec §12.1)", () => {
  it.each(corpus.refuse)("leaves out %j", (name) => {
    expect(exclusionReason(name, "file")).toBeDefined();
    expect(exclusionReason(name, "file")).not.toBe("assets/ holds PNG, JPEG, GIF and WebP images only");
  });

  it.each(corpus.accept)("packs %j", (name) => {
    expect(exclusionReason(name, "file")).toBeUndefined();
  });
});
