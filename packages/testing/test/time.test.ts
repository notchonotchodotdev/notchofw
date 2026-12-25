import { join } from "node:path";
import { describe, expect, it } from "vitest";
import type { DisplayInfo } from "../src/protocol.ts";
import { render } from "../src/render.ts";
import { answerAll, FakeProcess, fakePorts } from "./fakes.ts";

const project = "/work/plugin";
const files = {
  [join(project, "notcho.json")]: JSON.stringify({ id: "dev.example.one", permissions: [] }),
  [join(project, "src", "index.ts")]: "",
};

const external: DisplayInfo = {
  id: "ext",
  bounds: { x: 0, y: 0, width: 1920, height: 1080 },
  scale: 1,
  notch: null,
  menuBarHeight: 24,
  isBuiltin: false,
};

const after = (host: FakeProcess, type: string) => host.sent.slice(host.sent.findIndex((m) => m.type === type) + 1);
const sent = (host: FakeProcess) => after(host, "dev.load").map(({ type, payload }) => ({ type, payload }));
const system = (value: unknown) => ({ type: "host.event", payload: { type: "system", value } });

describe("time and system", () => {
  it("advances virtual time, by nothing too", async () => {
    const host = new FakeProcess();
    const r = await render(project, {}, fakePorts(files, host).ports);
    await r.advanceTime(1500);
    await r.advanceTime(0);
    expect(sent(host)).toEqual([
      { type: "test.advanceTime", payload: { ms: 1500 } },
      { type: "test.advanceTime", payload: { ms: 0 } },
    ]);
  });

  it("refuses a time that isn't a whole number of ms, zero or more", async () => {
    const host = new FakeProcess();
    const r = await render(project, {}, fakePorts(files, host).ports);
    for (const ms of [-1, 1.5, Number.NaN, Number.POSITIVE_INFINITY])
      await expect(r.advanceTime(ms)).rejects.toThrow(`advanceTime takes a whole number of ms, 0 or more, not ${ms}`);
    expect(sent(host)).toEqual([]);
  });

  it("sets the wall clock plugins read, before 1970 too", async () => {
    const host = new FakeProcess();
    const r = await render(project, {}, fakePorts(files, host).ports);
    await r.setClock(new Date("2026-12-23T09:30:00.250Z"));
    await r.setClock(new Date(-1));
    expect(sent(host)).toEqual([
      { type: "test.setClock", payload: { wall: Date.UTC(2026, 11, 23, 9, 30, 0, 250) } },
      { type: "test.setClock", payload: { wall: -1 } },
    ]);
  });

  it("refuses an invalid date", async () => {
    const host = new FakeProcess();
    const r = await render(project, {}, fakePorts(files, host).ports);
    await expect(r.setClock(new Date(Number.NaN))).rejects.toThrow("setClock takes a valid Date, not Invalid Date");
    expect(sent(host)).toEqual([]);
  });

  it("sleeps, wakes, locks and unlocks the screen, and goes full screen on the notch's display", async () => {
    const host = new FakeProcess();
    const r = await render(project, { display: external }, fakePorts(files, host).ports);
    await r.sleep();
    await r.wake();
    await r.lockScreen();
    await r.unlockScreen();
    await r.setFullScreen(true);
    await r.setFullScreen(false);
    expect(sent(host)).toEqual([
      system({ type: "willSleep" }),
      system({ type: "didWake" }),
      system({ type: "screenLocked" }),
      system({ type: "screenUnlocked" }),
      system({ type: "fullScreenChanged", value: { display: "ext", on: true } }),
      system({ type: "fullScreenChanged", value: { display: "ext", on: false } }),
    ]);
  });

  it("sends input to the display the core put the notch on, whatever the list's order", async () => {
    const builtIn: DisplayInfo = { ...external, id: "built-in", isBuiltin: true };
    // As the core does by default: the notch goes on the built-in display, and its state frame says so.
    const host = new FakeProcess((message, h) => {
      if (message.type === "test.setDisplays")
        h.write({ v: 1, type: "state.frame", payload: { seq: 1, state: { type: "idle" }, display: "built-in" } });
      answerAll(message, h);
    });
    const r = await render(project, {}, fakePorts(files, host).ports);
    for (const displays of [
      [external, builtIn],
      [builtIn, external],
    ]) {
      await r.setDisplays(displays);
      await r.hover();
      await r.setFullScreen(true);
      await r.pressHotkey();
    }
    const events = sent(host).filter(({ type }) => type === "host.event");
    expect(events).toEqual(
      Array(2)
        .fill([
          { type: "host.event", payload: { type: "pointer", value: { display: "built-in", kind: { type: "enter" } } } },
          system({ type: "fullScreenChanged", value: { display: "built-in", on: true } }),
          { type: "host.event", payload: { type: "hotkey", value: { display: "built-in" } } },
        ])
        .flat(),
    );
  });

  it("changes the displays, and until a state frame says where the notch is, input goes to the first", async () => {
    const host = new FakeProcess();
    const r = await render(project, {}, fakePorts(files, host).ports);
    await r.setDisplays([external]);
    await r.hover();
    expect(sent(host)).toEqual([
      { type: "test.setDisplays", payload: { displays: [external] } },
      { type: "host.event", payload: { type: "pointer", value: { display: "ext", kind: { type: "enter" } } } },
    ]);
  });

  it("sends the settings before any plugin loads", async () => {
    const host = new FakeProcess();
    await render(project, { settings: { hideInFullScreen: false } }, fakePorts(files, host).ports);
    expect(host.sent.map((m) => m.type)).toEqual(["hello", "test.setSettings", "test.grant", "dev.load"]);
    expect(host.sent[1]?.payload).toEqual({ hideInFullScreen: false });
  });
});
