import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { render } from "../src/render.ts";
import { answerAll, FakeProcess, fakePorts } from "./fakes.ts";

const project = "/work/plugin";
const files = {
  [join(project, "notcho.json")]: JSON.stringify({ id: "dev.example.one", permissions: ["network", "storage"] }),
  [join(project, "src", "index.ts")]: "",
};

const after = (host: FakeProcess, type: string) => host.sent.slice(host.sent.findIndex((m) => m.type === type) + 1);
const sent = (host: FakeProcess) => after(host, "dev.load").map(({ type, payload }) => ({ type, payload }));

describe("mocks", () => {
  it("mocks fetch, the clipboard and the store before the plugins load", async () => {
    const host = new FakeProcess();
    await render(
      project,
      {
        fetch: [
          { url: "https://example.com/a" },
          {
            url: "https://example.com/b",
            method: "POST",
            status: 201,
            headers: { "content-type": "application/json" },
            body: '{"ok":true}',
          },
        ],
        clipboard: "copied",
        storage: { "dev.example.one": { count: 3 } },
      },
      fakePorts(files, host).ports,
    );
    expect(host.sent.map(({ type, payload }) => ({ type, payload }))).toEqual([
      { type: "hello", payload: { versions: [1] } },
      { type: "test.mockFetch", payload: { url: "https://example.com/a", response: { status: 200, headers: [], body: "" } } },
      {
        type: "test.mockFetch",
        payload: {
          url: "https://example.com/b",
          method: "POST",
          response: { status: 201, headers: [["content-type", "application/json"]], body: "eyJvayI6dHJ1ZX0=" },
        },
      },
      { type: "test.setClipboard", payload: { text: "copied" } },
      { type: "test.setStorage", payload: { plugin: "dev.example.one", values: { count: 3 } } },
      { type: "test.grant", payload: { plugin: "dev.example.one", permissions: ["network", "storage"] } },
      expect.objectContaining({ type: "dev.load" }),
    ]);
  });

  it("reads the clipboard it was rendered with, until a plugin copies", async () => {
    const r = await render(project, { clipboard: "old text" }, fakePorts(files, new FakeProcess()).ports);
    expect(r.clipboard).toBe("old text");
    const copied = new FakeProcess((message, h) => {
      // As if the plugin copied while it loaded, after the seed.
      if (message.type === "dev.load") h.write({ v: 1, type: "test.clipboard", payload: { text: "from the plugin" } });
      answerAll(message, h);
    });
    expect((await render(project, { clipboard: "old text" }, fakePorts(files, copied).ports)).clipboard).toBe("from the plugin");
  });

  it("mocks fetch and sets the clipboard later, and sees what plugins copy", async () => {
    const host = new FakeProcess((message, h) => {
      // As if a plugin copied something while the clipboard was set.
      if ((message.payload as { text?: string }).text === "from the test")
        h.write({ v: 1, type: "test.clipboard", payload: { text: "from the plugin" } });
      answerAll(message, h);
    });
    const r = await render(project, {}, fakePorts(files, host).ports);
    expect(r.clipboard).toBeNull();
    await r.mockFetch({ url: "https://example.com/c", body: "ü" });
    await r.setClipboard("from the test");
    expect(r.clipboard).toBe("from the plugin");
    await r.setClipboard(null);
    expect(r.clipboard).toBeNull();
    expect(sent(host)).toEqual([
      { type: "test.mockFetch", payload: { url: "https://example.com/c", response: { status: 200, headers: [], body: "w7w=" } } },
      { type: "test.setClipboard", payload: { text: "from the test" } },
      { type: "test.setClipboard", payload: { text: null } },
    ]);
  });

  it("grants and denies permissions on top of what was granted", async () => {
    const host = new FakeProcess();
    const r = await render(project, { permissions: { "dev.example.one": ["network"] } }, fakePorts(files, host).ports);
    await r.grant(["storage", "network"]);
    await r.deny(["network"], "dev.example.one");
    await r.grant(["clipboard.read"], "dev.example.other");
    await r.deny(["network"], "dev.example.nobody");
    expect(sent(host).map((m) => m.payload)).toEqual([
      { plugin: "dev.example.one", permissions: ["network", "storage"] },
      { plugin: "dev.example.one", permissions: ["storage"] },
      { plugin: "dev.example.other", permissions: ["clipboard.read"] },
      { plugin: "dev.example.nobody", permissions: [] },
    ]);
  });

  it("rejects the action during which a fetch went unmatched", async () => {
    const host = new FakeProcess((message, h) => {
      if (message.type === "test.advanceTime")
        h.write({
          v: 1,
          type: "error",
          payload: { code: "unmatched-fetch", message: "no mockFetch matches GET https://x", requestId: message.id },
        });
      else answerAll(message, h);
    });
    const r = await render(project, {}, fakePorts(files, host).ports);
    await expect(r.advanceTime(10)).rejects.toThrow("unmatched-fetch: no mockFetch matches GET https://x");
  });

  it("keeps mocks to the render they were made in, since each has a test host of its own", async () => {
    const first = new FakeProcess();
    const second = new FakeProcess();
    const r = await render(project, { fetch: [{ url: "https://example.com/a" }], clipboard: "x" }, fakePorts(files, first).ports);
    await r.mockFetch({ url: "https://example.com/b" });
    await r.unmount();
    const next = await render(project, {}, fakePorts(files, second).ports);
    expect(second.sent.map((m) => m.type)).toEqual(["hello", "test.grant", "dev.load"]);
    expect(next.clipboard).toBeNull();
  });
});
