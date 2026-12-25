import { describe, expect, expectTypeOf, it, vi } from "vitest";
import corpus from "../../../crates/notcho-protocol/tests/fixtures/future-host.json" with { type: "json" };
import { useDisplay, useNotchState, usePlatform } from "../src/apis.ts";
import { Button, Text } from "../src/components.ts";
import { createPlugin, type Host, type PluginContext, type PluginDefinition } from "../src/plugin.ts";
import type { Environment, Platform, PublicState, Slot, UiEvent } from "../src/protocol.ts";
import { fakeHost, fakeTimers } from "./fake-host.ts";

// A newer 1.x core driving a bundle built with this SDK (spec §21); the corpus's `$comment` explains the cases.

/** The corpus's load info, as a newer core sends it, with the fake host's bridge. */
function newerHost(
  state: string = corpus.loadInfo.state,
  platform: string = corpus.loadInfo.platform,
  environment = corpus.loadInfo.environment,
) {
  const fake = fakeHost();
  const host = { ...fake.host, ...corpus.loadInfo, state, platform, environment } as unknown as Host;
  return { host, frames: fake.frames };
}

async function load(definition: PluginDefinition, state?: string, platform?: string, environment?: string) {
  const timers = fakeTimers();
  const { host, frames } = newerHost(state, platform, environment);
  const plugin = createPlugin(definition, timers.timers);
  await plugin.onLoad(host);
  return { plugin, frames, timers };
}

const shown = (frames: { slots: { expanded?: unknown } }[]) =>
  frames.map((f) => (f.slots.expanded as { props: { value: string } }).props.value);

describe("a newer core's load info: fields this SDK doesn't know are ignored", () => {
  it("gives the plugin its context, and supports reports every feature by name", async () => {
    const onLoad = vi.fn();
    await load({ expanded: () => null, onLoad });
    const [ctx] = onLoad.mock.calls[0] as [PluginContext];
    expect(ctx).toMatchObject(corpus.context);
    for (const [feature, supported] of Object.entries(corpus.supports)) expect(ctx.supports(feature), feature).toBe(supported);
  });

  it("gives useDisplay the fields it knows", async () => {
    const { frames } = await load({ expanded: () => <Text value={JSON.stringify(useDisplay())} /> });
    expect(JSON.parse(shown(frames)[0] as string)).toEqual(corpus.display);
  });
});

describe("a platform or environment this SDK doesn't know", () => {
  it("reaches the context as sent: each is an open string a plugin must not exhaust (§21)", async () => {
    const onLoad = vi.fn();
    await load({ expanded: () => null, onLoad }, undefined, corpus.platform, corpus.environment);
    const [ctx] = onLoad.mock.calls[0] as [PluginContext];
    expect(ctx.platform).toBe(corpus.platform);
    expect(ctx.environment).toBe(corpus.environment);
    expectTypeOf(corpus.platform).toExtend<PluginContext["platform"]>();
    expectTypeOf<Platform>().toExtend<PluginContext["platform"]>();
    expectTypeOf<Environment>().toExtend<PluginContext["environment"]>();
  });

  it("makes every check false, in the context and usePlatform alike, and leaves supports as it was", async () => {
    const onLoad = vi.fn();
    const Shown = () => <Text value={JSON.stringify(usePlatform())} />;
    const { frames } = await load({ expanded: Shown, onLoad }, undefined, corpus.platform, corpus.environment);
    const [ctx] = onLoad.mock.calls[0] as [PluginContext];
    const none = { isMacOS: false, isWindows: false, isLinux: false, isSimulator: false, isTest: false };
    expect(ctx).toMatchObject(none);
    expect(JSON.parse(shown(frames)[0] as string)).toEqual({ platform: corpus.platform, environment: corpus.environment, ...none });
    for (const [feature, supported] of Object.entries(corpus.supports)) expect(ctx.supports(feature), feature).toBe(supported);
  });
});

describe("a newer core's calls", () => {
  it("are not methods of the bundle, so the sandbox answers them with null (§13.2)", async () => {
    const { plugin } = await load({ expanded: () => null });
    for (const { method } of corpus.calls) expect(plugin, method).not.toHaveProperty(method);
  });

  it("mounting or unmounting a slot this SDK doesn't know does nothing", async () => {
    const { plugin, frames, timers } = await load({ expanded: () => <Text value="x" /> });
    for (const slot of corpus.slots as Slot[]) {
      plugin.mount(slot);
      plugin.unmount(slot);
    }
    expect(timers.tasks).toHaveLength(0);
    expect(frames).toHaveLength(1);
  });

  it("runs the handler of an event with fields this SDK doesn't know", async () => {
    const onPress = vi.fn();
    const { plugin } = await load({ expanded: () => <Button label="Go" onPress={onPress} /> });
    expect(plugin.dispatch(corpus.event as UiEvent)).toBe(true);
    expect(onPress).toHaveBeenCalledOnce();
  });
});

describe("a public state this SDK doesn't know", () => {
  it("is ignored: useNotchState keeps the last state it knew", async () => {
    const { plugin, frames, timers } = await load({ expanded: () => <Text value={useNotchState()} /> });
    const reads = corpus.states.map(({ state }) => {
      plugin.onStateChange(state as PublicState);
      if (timers.tasks.length > 0) timers.nextTask();
      return shown(frames).at(-1);
    });
    expect(reads).toEqual(corpus.states.map((s) => s.reads));
  });

  it("at load reads as compact", async () => {
    const { frames } = await load({ expanded: () => <Text value={useNotchState()} /> }, corpus.loadState.state);
    expect(shown(frames)).toEqual([corpus.loadState.reads]);
  });
});
