import { Window } from "happy-dom";
import { describe, expect, it } from "vitest";
import { Controls, type ControlsView, osOf, SLOW_MOTION } from "../src/controls.ts";
import type { Appearance, HostEvent, Platform } from "../src/protocol.ts";
import { FakeMotionQuery } from "./fakes.ts";

function setup(reducedMotion = new FakeMotionQuery()) {
  const window = new Window();
  const document = window.document as unknown as Document;
  const root = document.createElement("form");
  document.body.appendChild(root);
  const sent: HostEvent[] = [];
  const settings: [string, unknown][] = [];
  const views: ControlsView[] = [];
  const platforms: Platform[] = [];
  const reloads: boolean[] = [];
  const ports = {
    reload: (restart: boolean) => reloads.push(restart),
    send: (event: HostEvent) => sent.push(event),
    setting: (key: string, value: unknown) => settings.push([key, value]),
    platform: (platform: Platform) => platforms.push(platform),
  };
  const controls = new Controls(root, { ...ports, os: "windows", locale: "fr-CA", languages: ["fr-CA", "en"], reducedMotion }, (view) =>
    views.push(view),
  );
  const one = <E extends Element = HTMLInputElement>(selector: string) => {
    const found = root.querySelector(selector);
    if (!found) throw new Error(`nothing matches ${selector}: ${root.innerHTML}`);
    return found as unknown as E;
  };
  const fire = (target: Element, type: string) => target.dispatchEvent(new window.Event(type, { bubbles: true }) as unknown as Event);
  const click = (selector: string) => fire(one(selector), "click");
  const toggle = (selector: string, checked = true) => {
    const input = one(selector);
    input.checked = checked;
    fire(input, "change");
  };
  const choose = (selector: string, value: string) => {
    const select = one<HTMLSelectElement>(selector);
    select.value = value;
    fire(select, "change");
  };
  const rows = () => Array.from(root.querySelectorAll<HTMLElement>(".display"));
  const drain = () => sent.splice(0);
  const choices = () => Array.from(one<HTMLSelectElement>('[name="notchDisplay"]').options).map((o) => [o.value, o.textContent]);
  return { root, controls, sent, settings, platforms, reloads, views, one, click, toggle, choose, rows, drain, choices };
}

/** The appearance the page sends: the browser's locale and languages, everything else off. */
const appearance = (change: Partial<Appearance> = {}): Appearance => ({
  reduceMotion: false,
  increaseContrast: false,
  locale: "fr-CA",
  rightToLeft: false,
  languages: ["fr-CA", "en"],
  colorScheme: "light",
  ...change,
});

const displaysOf = (event: HostEvent | undefined) => {
  if (event?.type !== "displaysChanged") throw new Error(`not a display change: ${event?.type}`);
  return event.value;
};

describe("Controls", () => {
  it("starts on one 14-inch MacBook Pro and sends nothing until synced", () => {
    const { controls, sent, rows, one } = setup();
    expect(sent).toEqual([]);
    expect(rows()).toHaveLength(1);
    expect(one<HTMLSelectElement>(".display select").value).toBe("pro14");
    expect(controls.view.displays.map((d) => [d.id, d.bounds.width])).toEqual([["display-1", 1512]]);
    expect(one<HTMLButtonElement>('[name="remove"]').disabled).toBe(true);
  });

  it("labels every control, with buttons that don't submit and checkboxes", () => {
    const { root } = setup();
    expect(root.className).toBe("controls");
    expect(root.querySelector(".displays > .display")).not.toBeNull();
    const labels = Array.from(root.querySelectorAll("label, button")).map((e) => e.textContent);
    expect(labels).toEqual([
      "Hot reload",
      "Hot restart",
      "Full screen",
      "Hotkey",
      "Remove",
      "Add display",
      'Notch on Built-in displayMain displayDisplay 1: MacBook Pro 14"All displays',
      "Emulated OS macOSWindowsLinux",
      "Reduce Motion",
      "Increase Contrast",
      "Appearance LightDark",
      "Languages ",
      "Right to left",
      "Panel focused",
      "Slow motion",
      "Wallpaper DarkLight",
      "Sleep",
    ]);
    expect(Array.from(root.querySelectorAll("button")).every((b) => b.getAttribute("type") === "button")).toBe(true);
    const inputs = Array.from(root.querySelectorAll<HTMLInputElement>("label > input"));
    expect(inputs.filter((i) => i.type !== "checkbox").map((i) => i.name)).toEqual(["languages"]);
    expect(Array.from(root.querySelectorAll<HTMLOptionElement>('[name="wallpaper"] option')).map((o) => o.value)).toEqual([
      "dark",
      "light",
    ]);
  });

  it("offers every preset in each display's picker", () => {
    const { root } = setup();
    const options = Array.from(root.querySelectorAll<HTMLOptionElement>(".display option"));
    expect(options.map((o) => o.value)).toEqual(["air13", "air15", "pro14", "pro16", "uhd27", "hd1x", "hd2x"]);
    expect(options[0]?.textContent).toBe('MacBook Air 13"');
  });

  it("sends the whole setup when synced, for a core that may have restarted", () => {
    const { controls, sent, toggle, drain } = setup();
    controls.sync();
    expect(sent).toEqual([
      { type: "displaysChanged", value: controls.view.displays },
      {
        type: "appearanceChanged",
        value: appearance(),
      },
    ]);
    toggle('[name="fullScreen"]');
    toggle('[name="focus"]');
    toggle('[name="reduceMotion"]');
    drain();
    controls.sync();
    expect(sent.map((e) => e.type)).toEqual(["displaysChanged", "appearanceChanged", "system", "focus"]);
    expect(sent[2]).toEqual({ type: "system", value: { type: "fullScreenChanged", value: { display: "display-1", on: true } } });
    expect(sent[3]).toEqual({ type: "focus", value: true });
  });

  it("chooses the display the notch is on, as the display setting (§15.3): built-in, main, one display or all", () => {
    const { settings, choose, choices, one } = setup();
    expect(one<HTMLSelectElement>('[name="notchDisplay"]').value).toBe("builtIn");
    expect(choices()).toEqual([
      ["builtIn", "Built-in display"],
      ["main", "Main display"],
      ["display-1", 'Display 1: MacBook Pro 14"'],
      ["all", "All displays"],
    ]);
    for (const value of ["all", "main", "display-1", "builtIn"]) {
      choose('[name="notchDisplay"]', value);
      expect(choices(), "no choice reads as a removed display").toHaveLength(4);
    }
    expect(settings).toEqual([
      ["display", "all"],
      ["display", "main"],
      ["display", { id: "display-1" }],
      ["display", "builtIn"],
    ]);
  });

  it("lists each display as it is added or changes preset, and keeps a removed choice, which the core shows on the main display", () => {
    const { settings, click, choose, choices, one, root } = setup();
    click('[name="add"]');
    expect(choices()[3]).toEqual(["display-2", "Display 2: 1080p at 1×"]);
    choose('[name="notchDisplay"]', "display-2");
    choose('.display[data-display="display-2"] select', "uhd27");
    expect(choices()[3]).toEqual(["display-2", 'Display 2: 27" without notch']);
    expect(one<HTMLSelectElement>('[name="notchDisplay"]').value).toBe("display-2");
    root.querySelector<HTMLElement>('.display[data-display="display-2"] [name="remove"]')?.click();
    expect(choices()).toEqual([
      ["builtIn", "Built-in display"],
      ["main", "Main display"],
      ["display-1", 'Display 1: MacBook Pro 14"'],
      ["display-2", "A removed display: the notch is on the main display"],
      ["all", "All displays"],
    ]);
    expect(one<HTMLSelectElement>('[name="notchDisplay"]').value).toBe("display-2");
    expect(settings).toEqual([["display", { id: "display-2" }]]);
    choose('[name="notchDisplay"]', "all");
    expect(choices().map(([value]) => value)).toEqual(["builtIn", "main", "display-1", "all"]);
  });

  it("sends the display choice again on sync", () => {
    const { controls, settings, choose } = setup();
    controls.sync();
    expect(settings).toEqual([["display", "builtIn"]]);
    choose('[name="notchDisplay"]', "all");
    controls.sync();
    expect(settings.at(-1)).toEqual(["display", "all"]);
  });

  it("hot reloads and hot restarts the plugins from their buttons, which sync doesn't press (§16)", () => {
    const { controls, reloads, click, one } = setup();
    expect([one('[name="hotReload"]').textContent, one('[name="hotRestart"]').textContent]).toEqual(["Hot reload", "Hot restart"]);
    click('[name="hotReload"]');
    click('[name="hotRestart"]');
    controls.sync();
    expect(reloads).toEqual([false, true]);
  });

  it("emulates the developer's OS until another is picked, which is sent at once and again on sync (§16)", () => {
    const { controls, platforms, choose, one } = setup();
    const picker = one<HTMLSelectElement>('[name="platform"]');
    expect(Array.from(picker.options).map((o) => [o.value, o.textContent])).toEqual([
      ["macos", "macOS"],
      ["windows", "Windows"],
      ["linux", "Linux"],
    ]);
    expect(picker.value).toBe("windows");
    expect(platforms).toEqual([]);
    controls.sync();
    expect(platforms).toEqual(["windows"]);
    choose('[name="platform"]', "linux");
    expect(platforms).toEqual(["windows", "linux"]);
    controls.sync();
    expect(platforms.at(-1)).toBe("linux");
  });

  it.each([
    ["Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15", "macos"],
    ["Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36", "windows"],
    ["Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36", "linux"],
    ["Mozilla/5.0 (X11; Fedora; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0", "linux"],
    ["Mozilla/5.0 (X11; FreeBSD amd64)", "macos"],
  ] as const)("takes the developer's OS from the browser: %s", (agent, os) => {
    expect(osOf(agent)).toBe(os);
  });

  it("re-sends a sleeping Mac's sleep on sync", () => {
    const { controls, sent, click, drain } = setup();
    click('[name="sleep"]');
    drain();
    controls.sync();
    expect(sent.at(-1)).toEqual({ type: "system", value: { type: "willSleep" } });
  });

  it("switches a display's preset in place, keeping its id so an open panel stays open", () => {
    const { sent, views, choose, rows } = setup();
    const row = rows()[0];
    choose(".display select", "air15");
    const [display] = displaysOf(sent[0]);
    expect(display?.id).toBe("display-1");
    expect(display?.bounds).toEqual({ x: 0, y: 0, width: 1710, height: 1112 });
    expect(views.at(-1)?.displays).toEqual([display]);
    expect(rows()[0]).toBe(row);
  });

  it("switches only the display whose preset changed, moving the ones to its right", () => {
    const { sent, click, root, drain } = setup();
    click('[name="add"]');
    drain();
    const select = root.querySelector<HTMLSelectElement>('.display[data-display="display-2"] select') as HTMLSelectElement;
    select.value = "uhd27";
    select.dispatchEvent(new (root.ownerDocument.defaultView as unknown as typeof globalThis).Event("change", { bubbles: true }));
    click('[name="add"]');
    expect(displaysOf(sent[0]).map((d) => [d.id, d.bounds.x, d.bounds.width])).toEqual([
      ["display-1", 0, 1512],
      ["display-2", 1512, 2560],
    ]);
    expect(displaysOf(sent[1]).map((d) => d.bounds.x)).toEqual([0, 1512, 4072]);
  });

  it("adds and removes displays, each with its own id", () => {
    const { sent, click, rows, one, root, drain } = setup();
    click('[name="add"]');
    expect(displaysOf(sent[0]).map((d) => [d.id, d.bounds.x, d.notch])).toEqual([
      ["display-1", 0, { x: 662, y: 0, width: 188, height: 32 }],
      ["display-2", 1512, null],
    ]);
    expect(rows()).toHaveLength(2);
    expect(one<HTMLButtonElement>('[name="remove"]').disabled).toBe(false);
    drain();
    root
      .querySelector('.display[data-display="display-1"] [name="remove"]')
      ?.dispatchEvent(new (root.ownerDocument.defaultView as unknown as typeof globalThis).Event("click", { bubbles: true }));
    expect(displaysOf(sent[0]).map((d) => [d.id, d.bounds.x])).toEqual([["display-2", 0]]);
    expect(rows().map((r) => r.dataset.display)).toEqual(["display-2"]);
    click('[name="add"]');
    expect(rows().map((r) => r.dataset.display)).toEqual(["display-2", "display-3"]);
  });

  it("forgets a removed display's full screen", () => {
    const { controls, sent, click, root, drain } = setup();
    click('[name="add"]');
    const second = '.display[data-display="display-2"]';
    const input = root.querySelector<HTMLInputElement>(`${second} [name="fullScreen"]`) as HTMLInputElement;
    input.checked = true;
    input.dispatchEvent(new (root.ownerDocument.defaultView as unknown as typeof globalThis).Event("change", { bubbles: true }));
    expect(sent.at(-1)).toEqual({ type: "system", value: { type: "fullScreenChanged", value: { display: "display-2", on: true } } });
    root
      .querySelector(`${second} [name="remove"]`)
      ?.dispatchEvent(new (root.ownerDocument.defaultView as unknown as typeof globalThis).Event("click", { bubbles: true }));
    drain();
    controls.sync();
    expect(sent.map((e) => e.type)).toEqual(["displaysChanged", "appearanceChanged"]);
  });

  it("re-sends only the full screens still on", () => {
    const { controls, sent, toggle, drain } = setup();
    toggle('[name="fullScreen"]');
    toggle('[name="fullScreen"]', false);
    drain();
    controls.sync();
    expect(sent.map((e) => e.type)).toEqual(["displaysChanged", "appearanceChanged"]);
  });

  it("toggles full screen per display and presses the hotkey on a display", () => {
    const { sent, toggle, click } = setup();
    toggle('[name="fullScreen"]');
    toggle('[name="fullScreen"]', false);
    click('[name="hotkey"]');
    expect(sent).toEqual([
      { type: "system", value: { type: "fullScreenChanged", value: { display: "display-1", on: true } } },
      { type: "system", value: { type: "fullScreenChanged", value: { display: "display-1", on: false } } },
      { type: "hotkey", value: { display: "display-1" } },
    ]);
  });

  it("puts the Mac to sleep and wakes it", () => {
    const { sent, click, one } = setup();
    const button = one<HTMLButtonElement>('[name="sleep"]');
    expect(button.textContent).toBe("Sleep");
    click('[name="sleep"]');
    expect(button.textContent).toBe("Wake");
    click('[name="sleep"]');
    expect(button.textContent).toBe("Sleep");
    expect(sent).toEqual([
      { type: "system", value: { type: "willSleep" } },
      { type: "system", value: { type: "didWake" } },
    ]);
  });

  it("sends appearance changes: Reduce Motion and right-to-left", () => {
    const { sent, views, toggle } = setup();
    toggle('[name="reduceMotion"]');
    toggle('[name="rightToLeft"]');
    expect(sent).toEqual([
      { type: "appearanceChanged", value: appearance({ reduceMotion: true }) },
      { type: "appearanceChanged", value: appearance({ reduceMotion: true, rightToLeft: true }) },
    ]);
    expect(views.at(-1)).toMatchObject({ reduceMotion: true, rightToLeft: true });
  });

  it("starts Reduce Motion from the browser's preference, which a restarted core is sent", () => {
    const { controls, sent, one } = setup(new FakeMotionQuery(true));
    expect(one('[name="reduceMotion"]').checked).toBe(true);
    expect(controls.view.reduceMotion).toBe(true);
    controls.sync();
    expect(sent).toContainEqual({ type: "appearanceChanged", value: appearance({ reduceMotion: true }) });
  });

  it("follows the browser's preference as it changes, until the user toggles the control", () => {
    const query = new FakeMotionQuery();
    const { controls, sent, views, one, toggle } = setup(query);
    query.set(true);
    expect(one('[name="reduceMotion"]').checked).toBe(true);
    expect(views.at(-1)?.reduceMotion).toBe(true);
    query.set(false);
    expect(controls.view.reduceMotion).toBe(false);
    toggle('[name="reduceMotion"]');
    query.set(false);
    query.set(true);
    query.set(false);
    expect(one('[name="reduceMotion"]').checked).toBe(true);
    expect(controls.view.reduceMotion).toBe(true);
    expect(sent).toEqual([
      { type: "appearanceChanged", value: appearance({ reduceMotion: true }) },
      { type: "appearanceChanged", value: appearance() },
      { type: "appearanceChanged", value: appearance({ reduceMotion: true }) },
    ]);
  });

  it("sends the preferences plugins read: Increase Contrast, the color scheme and the languages", () => {
    const { sent, toggle, choose, one } = setup();
    toggle('[name="increaseContrast"]');
    choose('[name="colorScheme"]', "dark");
    const languages = one('[name="languages"]');
    expect(languages.value).toBe("fr-CA, en");
    choose('[name="languages"]', " ar-EG ,, en ");
    // Left empty, the languages are the browser's again.
    choose('[name="languages"]', " ");
    expect(sent).toEqual([
      { type: "appearanceChanged", value: appearance({ increaseContrast: true }) },
      { type: "appearanceChanged", value: appearance({ increaseContrast: true, colorScheme: "dark" }) },
      { type: "appearanceChanged", value: appearance({ increaseContrast: true, colorScheme: "dark", languages: ["ar-EG", "en"] }) },
      { type: "appearanceChanged", value: appearance({ increaseContrast: true, colorScheme: "dark" }) },
    ]);
    expect(languages.value).toBe("fr-CA, en");
  });

  it("sends panel focus", () => {
    const { sent, toggle } = setup();
    toggle('[name="focus"]');
    toggle('[name="focus"]', false);
    expect(sent).toEqual([
      { type: "focus", value: true },
      { type: "focus", value: false },
    ]);
  });

  it("keeps the wallpaper and slow motion to the page, telling the core nothing", () => {
    const { sent, views, toggle, choose, controls } = setup();
    expect(controls.view).toMatchObject({ wallpaper: "dark", slowMotion: 1, rightToLeft: false, reduceMotion: false });
    choose('[name="wallpaper"]', "light");
    expect(views.at(-1)?.wallpaper).toBe("light");
    toggle('[name="slowMotion"]');
    expect(views.at(-1)?.slowMotion).toBe(SLOW_MOTION);
    toggle('[name="slowMotion"]', false);
    expect(views.at(-1)?.slowMotion).toBe(1);
    expect(sent).toEqual([]);
  });
});
