import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { clipboard, notch, openUrl, useDisplay, useNotchState, usePermissions, usePlatform, usePreferences } from "../src/apis.ts";
import { Text } from "../src/components.ts";
import { GestureRequiredError, PermissionNotDeclaredError } from "../src/errors.ts";
import { useEffect } from "../src/hooks.ts";
import { bindHost } from "../src/host.ts";
import { createPlugin, type SlotComponent } from "../src/plugin.ts";
import { builtIn, everyPermission, fakeHost, fakeTimers } from "./fake-host.ts";

let fake = fakeHost();
beforeEach(() => {
  fake = fakeHost();
  bindHost(fake.host);
});
afterEach(() => vi.restoreAllMocks());

describe("notch", () => {
  it("sets the plugin active or inactive", async () => {
    await notch.setActive(true);
    await notch.setActive(false);
    expect(fake.calls).toEqual([
      ["notch.setActive", true],
      ["notch.setActive", false],
    ]);
  });

  it.each([true, false])("expand resolves %s, as the core answers", async (shown) => {
    fake.replies.set("notch.expand", () => shown);
    await expect(notch.expand({ duration: 3000 })).resolves.toBe(shown);
    await expect(notch.expand()).resolves.toBe(shown);
    expect(fake.calls).toEqual([
      ["notch.expand", { duration: 3000 }],
      ["notch.expand", {}],
    ]);
  });

  it("expand resolves false for anything but true", async () => {
    fake.replies.set("notch.expand", () => "yes");
    await expect(notch.expand()).resolves.toBe(false);
  });

  it("expand throws PermissionNotDeclaredError at once without notch.alert", () => {
    bindHost(fakeHost({ declared: [] }).host);
    expect(() => notch.expand()).toThrow(PermissionNotDeclaredError);
  });

  it("collapses", async () => {
    await notch.collapse();
    expect(fake.calls).toEqual([["notch.collapse", null]]);
  });

  it("sets the expanded size to a preset or a custom size, which the host clamps", async () => {
    for (const preset of ["small", "medium", "large"] as const) await notch.setExpandedSize(preset);
    await notch.setExpandedSize({ width: 9999, height: 1 });
    expect(fake.calls).toEqual([
      ["notch.setExpandedSize", "small"],
      ["notch.setExpandedSize", "medium"],
      ["notch.setExpandedSize", "large"],
      ["notch.setExpandedSize", { width: 9999, height: 1 }],
    ]);
  });

  it("sets the compact size to a preset or a custom width", async () => {
    await notch.setCompactSize("small");
    await notch.setCompactSize({ width: 60 });
    expect(fake.calls).toEqual([
      ["notch.setCompactSize", "small"],
      ["notch.setCompactSize", { width: 60 }],
    ]);
  });

  it.each([["huge"], [{ width: 360 }], [{ width: "360", height: 96 }], [null], [42]])(
    "refuses the expanded size %j with a TypeError, sending nothing",
    (size) => {
      expect(() => notch.setExpandedSize(size as never)).toThrow(
        new TypeError(
          `notch.setExpandedSize takes "small", "medium", "large" or { width, height } in points; got ${JSON.stringify(size)}.`,
        ),
      );
      expect(fake.calls).toEqual([]);
    },
  );

  it.each([["tiny"], ["toString"], [{}], [{ width: null }], [undefined]])("refuses the compact size %j with a TypeError", (size) => {
    expect(() => notch.setCompactSize(size as never)).toThrow(TypeError);
    expect(() => notch.setCompactSize(size as never)).toThrow(
      'notch.setCompactSize takes "small", "medium", "large" or { width } in points',
    );
    expect(fake.calls).toEqual([]);
  });

  it("refuses a custom size that isn't a finite number", () => {
    expect(() => notch.setCompactSize({ width: Number.NaN })).toThrow(TypeError);
    expect(fake.calls).toEqual([]);
  });

  it("sends only the appearance fields given, for the host to merge and clamp", async () => {
    await notch.setAppearance({ cornerRadius: { compact: { bottom: 900 } } });
    await notch.setAppearance({ background: "#202020" });
    expect(fake.calls).toEqual([
      ["notch.setAppearance", { cornerRadius: { compact: { bottom: 900 } } }],
      ["notch.setAppearance", { background: "#202020" }],
    ]);
  });

  it("refuses an appearance with a radius that isn't a finite number", () => {
    expect(() => notch.setAppearance({ cornerRadius: { expanded: { top: Number.NaN } } })).toThrow(TypeError);
  });
});

describe("clipboard and openUrl", () => {
  it("reads clipboard text, or an empty string when there is none", async () => {
    fake.replies.set("clipboard.readText", () => "copied");
    await expect(clipboard.readText()).resolves.toBe("copied");
    fake.replies.set("clipboard.readText", () => null);
    await expect(clipboard.readText()).resolves.toBe("");
  });

  it("writes clipboard text and opens links", async () => {
    await clipboard.writeText("hello");
    await openUrl("https://notcho.dev");
    expect(fake.calls).toEqual([
      ["clipboard.writeText", "hello"],
      ["openUrl", "https://notcho.dev"],
    ]);
  });

  it("rejects with GestureRequiredError outside a handler's gesture window", async () => {
    fake.reject("clipboard.writeText", "GestureRequiredError");
    fake.reject("openUrl", "GestureRequiredError");
    await expect(clipboard.writeText("x")).rejects.toBeInstanceOf(GestureRequiredError);
    await expect(openUrl("https://notcho.dev")).rejects.toBeInstanceOf(GestureRequiredError);
  });
});

describe("useNotchState, useDisplay and usePermissions", () => {
  async function load(component: SlotComponent) {
    const timers = fakeTimers();
    const { host, frames } = fakeHost();
    const plugin = createPlugin({ expanded: component }, timers.timers);
    await plugin.onLoad(host);
    return { plugin, frames, timers };
  }

  it("useNotchState starts from the load info's state and follows the core's changes", async () => {
    const { plugin, frames, timers } = await load(() => <Text value={useNotchState()} />);
    plugin.onStateChange("expanded");
    timers.nextTask();
    expect(frames.map((f) => f.slots.expanded?.props)).toEqual([{ value: "compact" }, { value: "expanded" }]);
  });

  it("useDisplay gives the display's size, scale and whether it has a notch, and follows changes", async () => {
    const Shown = () => {
      const { width, height, scale, hasNotch } = useDisplay();
      return <Text value={`${width}×${height} @${scale}x, notch: ${hasNotch}`} />;
    };
    const { plugin, frames, timers } = await load(Shown);
    plugin.onDisplayChange({ ...builtIn, bounds: { x: 0, y: 0, width: 1920, height: 1080 }, scale: 1, notch: null });
    timers.nextTask();
    expect(frames.map((f) => f.slots.expanded?.props)).toEqual([
      { value: "1512×982 @2x, notch: true" },
      { value: "1920×1080 @1x, notch: false" },
    ]);
  });

  it("usePermissions starts from the load info's grants and follows the core's permissions events", async () => {
    const { plugin, frames, timers } = await load(() => <Text value={usePermissions().join(", ")} />);
    plugin.onPermissionsChange(["storage"]);
    timers.nextTask();
    plugin.onPermissionsChange([]);
    timers.nextTask();
    expect(frames.map((f) => f.slots.expanded?.props)).toEqual([
      { value: everyPermission.join(", ") },
      { value: "storage" },
      { value: "" },
    ]);
  });

  it("usePreferences starts from the load info's and re-renders on a change without remounting", async () => {
    let mounts = 0;
    const Shown = () => {
      useEffect(() => {
        mounts += 1;
      }, []);
      const p = usePreferences();
      return <Text value={`${p.languages.join(",")} ${p.layoutDirection} ${p.colorScheme} ${p.reduceMotion} ${p.increaseContrast}`} />;
    };
    const { plugin, frames, timers } = await load(Shown);
    plugin.onPreferencesChange({
      languages: ["he", "en"],
      layoutDirection: "rtl",
      reduceMotion: true,
      increaseContrast: true,
      colorScheme: "dark",
    });
    timers.nextTask();
    expect(frames.map((f) => f.slots.expanded?.props)).toEqual([
      { value: "en ltr light false false" },
      { value: "he,en rtl dark true true" },
    ]);
    expect(mounts).toBe(1);
  });

  it.each([
    ["macos", "app", "macOS app"],
    ["windows", "simulator", "Windows simulator"],
    ["linux", "test", "Linux test"],
  ] as const)("usePlatform tells %s in the %s environment apart from the others", async (platform, environment, shown) => {
    const timers = fakeTimers();
    const { host, frames } = fakeHost();
    Object.assign(host, { platform, environment });
    const Shown = () => {
      const p = usePlatform();
      const os = [p.isMacOS && "macOS", p.isWindows && "Windows", p.isLinux && "Linux"].filter(Boolean);
      const where = [p.environment === "app" && "app", p.isSimulator && "simulator", p.isTest && "test"].filter(Boolean);
      return <Text value={`${os.join("+")} ${where.join("+")}`} />;
    };
    await createPlugin({ expanded: Shown }, timers.timers).onLoad(host);
    expect(frames[0]?.slots.expanded?.props).toEqual({ value: shown });
  });

  it("each load starts from its own load info", async () => {
    const Shown = () => <Text value={`${useNotchState()}, notch: ${useDisplay().hasNotch}`} />;
    const first = await load(Shown);
    expect(first.frames[0]?.slots.expanded?.props).toEqual({ value: "compact, notch: true" });
    const timers = fakeTimers();
    const { host, frames } = fakeHost();
    host.state = "peek";
    host.display = { ...builtIn, notch: null };
    host.granted = ["storage"];
    const Granted = () => <Text value={`${usePermissions().length}`} />;
    await createPlugin({ expanded: Shown, compact: { leading: Granted } }, timers.timers).onLoad(host);
    expect(frames[0]?.slots.expanded?.props).toEqual({ value: "peek, notch: false" });
    expect(frames[0]?.slots.compactLeading?.props).toEqual({ value: "1" });
  });

  it.each(["useNotchState", "useDisplay", "usePermissions", "usePlatform"])("%s is an error before the plugin loads", async (name) => {
    vi.resetModules();
    const apis = await import("../src/apis.ts");
    const { Root } = await import("../src/reconciler.ts");
    const { HandlerTable } = await import("../src/handlers.ts");
    const uses: Record<string, () => unknown> = {
      useNotchState: () => apis.useNotchState(),
      useDisplay: () => apis.useDisplay().width,
      usePermissions: () => apis.usePermissions().length,
      usePlatform: () => apis.usePlatform().platform,
    };
    const use = uses[name] as () => unknown;
    const root = new Root(() => <Text value={String(use())} />, new HandlerTable().slot("expanded"));
    expect(() => root.render()).toThrow(`${name} was used before the plugin loaded.`);
  });
});
