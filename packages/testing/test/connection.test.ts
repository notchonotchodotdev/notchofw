import { describe, expect, it } from "vitest";
import { Connection } from "../src/connection.ts";
import { FakeProcess } from "./fakes.ts";

describe("Connection", () => {
  it("numbers requests and resolves each with its answer", async () => {
    const host = new FakeProcess();
    const connection = new Connection(host);
    await connection.request("hello", { versions: [1] });
    await connection.request("test.grant", { plugin: "a.b.c", permissions: [] });
    expect(host.sent).toEqual([
      { v: 1, id: "1", type: "hello", payload: { versions: [1] } },
      { v: 1, id: "2", type: "test.grant", payload: { plugin: "a.b.c", permissions: [] } },
    ]);
  });

  it("rejects a request answered with an error that names it", async () => {
    const host = new FakeProcess((message, h) =>
      h.write({ v: 1, type: "error", payload: { code: "load-failed", message: "boom", requestId: message.id } }),
    );
    await expect(new Connection(host).request("dev.load", {})).rejects.toThrow("load-failed: boom");
  });

  it("rejects what is waiting on an error that names no request", async () => {
    const host = new FakeProcess((_, h) => h.write({ v: 1, type: "error", payload: { code: "malformed", message: "bad" } }));
    await expect(new Connection(host).request("hello", {})).rejects.toThrow("malformed: bad");
  });

  it("rejects what is waiting when the host exits, with what it printed", async () => {
    const host = new FakeProcess((_, h) => h.exit(101, "thread panicked"));
    await expect(new Connection(host).request("hello", {})).rejects.toThrow(/exited with code 101.*thread panicked/s);
  });

  it("puts the host's reason on the first line, without the trailing newline", async () => {
    const host = new FakeProcess((_, h) => h.exit(1, "notcho test-host: set NOTCHO_TEST_HOST to a test host\n"));
    await expect(new Connection(host).request("hello", {})).rejects.toThrow(
      /^The test host exited with code 1: notcho test-host: set NOTCHO_TEST_HOST to a test host$/,
    );
  });

  it("refuses requests once the host has exited", async () => {
    const host = new FakeProcess();
    const connection = new Connection(host);
    host.exit(1, "");
    await expect(connection.request("hello", {})).rejects.toThrow(/^The test host exited with code 1\.$/);
  });

  it("keeps frames, alerts, plugin errors and logs in order", () => {
    const host = new FakeProcess();
    const connection = new Connection(host);
    const frame = { seq: 1, plugin: "a.b.c", revision: 1, slots: { expanded: null } };
    host.write({ v: 1, type: "render.frame", payload: frame });
    host.write({ v: 1, type: "plugin.error", payload: { plugin: "a.b.c", message: "x" } });
    host.write({ v: 1, type: "plugin.log", payload: { plugin: "a.b.c", level: "info", message: "y" } });
    host.write({ v: 1, type: "plugin.loaded", payload: { plugin: "a.b.c", version: "1.0.0" } });
    host.write({ v: 1, type: "test.alert", payload: { plugin: "a.b.c", duration: 1000 } });
    host.write("not json");
    host.write("null");
    expect(connection.frames).toEqual([frame]);
    expect(connection.alerts).toEqual([{ plugin: "a.b.c", duration: 1000 }]);
    expect(connection.errors).toEqual([{ plugin: "a.b.c", message: "x" }]);
    expect(connection.logs).toEqual([{ plugin: "a.b.c", level: "info", message: "y" }]);
  });

  it("ignores an answer to a request nobody waits for", () => {
    const host = new FakeProcess();
    const connection = new Connection(host);
    host.write({ v: 1, id: "9", type: "hello", payload: null });
    host.write({ v: 1, type: "error", payload: { code: "x", message: "y", requestId: "9" } });
    expect(connection.frames).toEqual([]);
  });

  it("leaves a request waiting when an error names another", async () => {
    let answer = () => {};
    const host = new FakeProcess((message, h) => {
      h.write({ v: 1, type: "error", payload: { code: "x", message: "y", requestId: "99" } });
      answer = () => h.write({ v: 1, id: message.id, type: message.type, payload: null });
    });
    const waiting = new Connection(host).request("hello", {});
    answer();
    await expect(waiting).resolves.toBeUndefined();
  });

  it("closes the host and waits for it to exit", async () => {
    const host = new FakeProcess();
    const connection = new Connection(host);
    await expect(connection.close()).resolves.toBe(0);
    expect(host.closed).toBe(true);
  });
});
