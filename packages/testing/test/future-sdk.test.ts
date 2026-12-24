import { describe, expect, it } from "vitest";
import corpus from "../../../crates/notcho-protocol/tests/fixtures/future-sdk.json" with { type: "json" };
import { Connection } from "../src/connection.ts";
import { FakeProcess } from "./fakes.ts";

// The forward-compatibility corpus notcho-protocol also runs (crates/notcho-protocol/tests/future_sdk.rs); its
// `$comment` explains the case format.

describe("@notcho/test and a newer test host (spec §14.2, §21)", () => {
  it.each(corpus.toClient.map((c) => [c.name, c] as const))("%s", (_, c) => {
    const host = new FakeProcess();
    const connection = new Connection(host);
    host.write(c.message);
    const read = c.expect === "accepted" ? [{ plugin: "com.example.future", message: "hello from 1.4" }] : [];
    expect(connection.logs).toEqual(read.map((log) => expect.objectContaining(log)));
    expect(host.sent).toEqual([]);
  });
});
