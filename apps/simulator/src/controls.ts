import { layout, PRESETS, type PresetId, type SimulatedDisplay } from "./displays.ts";
import type { ColorScheme, DisplayInfo, HostEvent, Platform } from "./protocol.ts";

/** What the controls need from outside: where host events go, and the browser's locale and languages. */
export interface ControlsPorts {
  send(event: HostEvent): void;
  /** Sets a user setting (§15.6) in the core, as the settings file spells it: the display choice. */
  setting(key: string, value: unknown): void;
  /** Sets the OS plugins run as (§16), which reloads them. */
  platform(platform: Platform): void;
  /** Loads every running plugin again with its latest code: a hot reload, or with `restart` a hot restart (§16). */
  reload(restart: boolean): void;
  /** The OS emulated until another is picked: the developer's own. */
  os: Platform;
  locale: string;
  /** The browser's preferred languages, the languages plugins get until others are typed. */
  languages: readonly string[];
  /** The browser's `(prefers-reduced-motion: reduce)` query: Reduce Motion starts from it and follows it until the user toggles the control. */
  reducedMotion: MotionQuery;
}

/** The part of a `MediaQueryList` the controls read. */
export interface MotionQuery {
  matches: boolean;
  addEventListener(type: "change", listener: (event: { matches: boolean }) => void): void;
}

/** What the controls tell the page: the displays to draw and the settings only the page uses. */
export interface ControlsView {
  displays: DisplayInfo[];
  rightToLeft: boolean;
  /** The Reduce Motion control, which the stylesheet's motion rules follow as they do the browser's preference. */
  reduceMotion: boolean;
  wallpaper: "dark" | "light";
  /** How many times slower animations run; 1 is real time. */
  slowMotion: number;
}

/** The developer's OS, from the browser's user agent; macOS for one notcho has no host for. */
export const osOf = (userAgent: string): Platform =>
  userAgent.includes("Windows") ? "windows" : userAgent.includes("Linux") ? "linux" : "macos";

/** Slow motion's factor, as in the iOS Simulator. */
export const SLOW_MOTION = 10;

/**
 * The simulator's controls (spec §16): hot reload and hot restart, display presets and several displays, full screen and the hotkey per display,
 * sleep and wake, the display the notch is on, the emulated OS, panel focus, the user's preferences (Reduce Motion,
 * Increase Contrast, right-to-left layout, the color scheme and the languages), the wallpaper and slow motion. Each change goes to the core as the host event a Mac would send, as the setting a Mac's
 * Settings would set, or as the OS plugins run as; `sync` sends the whole setup to a core that may have restarted.
 */
export class Controls {
  private readonly root: HTMLElement;
  private readonly ports: ControlsPorts;
  private readonly changed: (view: ControlsView) => void;
  private readonly list: HTMLElement;
  private screens: SimulatedDisplay[] = [{ id: "display-1", preset: "pro14" }];
  private added = 1;
  private readonly fullScreen = new Set<string>();
  private settings = {
    reduceMotion: false,
    increaseContrast: false,
    rightToLeft: false,
    colorScheme: "light" as ColorScheme,
    focused: false,
    asleep: false,
  };
  private languages: string[];
  /** The display setting (§15.3): `builtIn`, `main`, `all`, or a display's id, kept when that display is removed. */
  private display = "builtIn";
  private readonly picker: HTMLSelectElement;
  private readonly os: HTMLSelectElement;
  view: ControlsView;

  constructor(root: HTMLElement, ports: ControlsPorts, changed: (view: ControlsView) => void) {
    this.root = root;
    this.ports = ports;
    this.changed = changed;
    this.settings.reduceMotion = ports.reducedMotion.matches;
    this.view = {
      displays: layout(this.screens),
      rightToLeft: false,
      reduceMotion: this.settings.reduceMotion,
      wallpaper: "dark",
      slowMotion: 1,
    };
    root.classList.add("controls");
    this.list = this.element("div", "displays");
    const add = this.button("add", "Add display", () => {
      this.screens = [...this.screens, { id: `display-${++this.added}`, preset: "hd1x" }];
      this.displaysChanged();
      this.drawDisplays();
    });
    const sleep = this.button("sleep", "Sleep", () => {
      this.settings.asleep = !this.settings.asleep;
      sleep.textContent = this.settings.asleep ? "Wake" : "Sleep";
      this.ports.send({ type: "system", value: { type: this.settings.asleep ? "willSleep" : "didWake" } });
    });
    const wallpaper = this.element("select");
    wallpaper.setAttribute("name", "wallpaper");
    wallpaper.append(this.option("dark", "Dark"), this.option("light", "Light"));
    wallpaper.addEventListener("change", () => {
      this.update({ wallpaper: (wallpaper as HTMLSelectElement).value as ControlsView["wallpaper"] });
    });
    this.picker = this.element("select") as HTMLSelectElement;
    this.picker.setAttribute("name", "notchDisplay");
    this.picker.addEventListener("change", () => {
      this.display = this.picker.value;
      this.ports.setting("display", this.displaySetting());
      this.drawPicker();
    });
    this.os = this.element("select") as HTMLSelectElement;
    this.os.setAttribute("name", "platform");
    this.os.append(this.option("macos", "macOS"), this.option("windows", "Windows"), this.option("linux", "Linux"));
    this.os.value = ports.os;
    this.os.addEventListener("change", () => this.ports.platform(this.os.value as Platform));
    this.languages = [...ports.languages];
    const languages = this.element("input") as HTMLInputElement;
    languages.name = "languages";
    languages.value = this.languages.join(", ");
    languages.addEventListener("change", () => {
      const typed = languages.value.split(",").flatMap((tag) => (tag.trim() === "" ? [] : [tag.trim()]));
      // Left empty, they are the browser's again.
      this.languages = typed.length > 0 ? typed : [...ports.languages];
      languages.value = this.languages.join(", ");
      this.ports.send(this.appearance());
    });
    const colorScheme = this.element("select") as HTMLSelectElement;
    colorScheme.setAttribute("name", "colorScheme");
    colorScheme.append(this.option("light", "Light"), this.option("dark", "Dark"));
    colorScheme.addEventListener("change", () => {
      this.settings.colorScheme = colorScheme.value as ColorScheme;
      this.ports.send(this.appearance());
    });
    const setReduceMotion = (on: boolean) => {
      this.settings.reduceMotion = on;
      this.ports.send(this.appearance());
      this.update({ reduceMotion: on });
    };
    let toggled = false;
    const reduceMotion = this.checkbox("reduceMotion", "Reduce Motion", (on) => {
      toggled = true;
      setReduceMotion(on);
    });
    const reduceMotionInput = reduceMotion.querySelector("input") as HTMLInputElement;
    reduceMotionInput.checked = this.settings.reduceMotion;
    ports.reducedMotion.addEventListener("change", ({ matches }) => {
      if (toggled) return;
      reduceMotionInput.checked = matches;
      setReduceMotion(matches);
    });
    // Hot reload keeps the plugins' state; hot restart starts them afresh, persisted storage kept (ADR 0029).
    const reload = this.button("hotReload", "Hot reload", () => this.ports.reload(false));
    const restart = this.button("hotRestart", "Hot restart", () => this.ports.reload(true));
    root.append(
      reload,
      restart,
      this.list,
      add,
      this.labelled("Notch on ", this.picker),
      this.labelled("Emulated OS ", this.os),
      reduceMotion,
      this.checkbox("increaseContrast", "Increase Contrast", (on) => {
        this.settings.increaseContrast = on;
        this.ports.send(this.appearance());
      }),
      this.labelled("Appearance ", colorScheme),
      this.labelled("Languages ", languages),
      this.checkbox("rightToLeft", "Right to left", (on) => {
        this.settings.rightToLeft = on;
        this.ports.send(this.appearance());
        this.update({ rightToLeft: on });
      }),
      this.checkbox("focus", "Panel focused", (on) => {
        this.settings.focused = on;
        this.ports.send({ type: "focus", value: on });
      }),
      this.checkbox("slowMotion", "Slow motion", (on) => this.update({ slowMotion: on ? SLOW_MOTION : 1 })),
      this.labelled("Wallpaper ", wallpaper),
      sleep,
    );
    this.drawDisplays();
    this.drawPicker();
  }

  /** Sends the whole setup, so a core that restarted sees the displays and settings the page shows. */
  sync() {
    this.ports.send({ type: "displaysChanged", value: this.view.displays });
    this.ports.setting("display", this.displaySetting());
    this.ports.platform(this.os.value as Platform);
    this.ports.send(this.appearance());
    for (const display of this.fullScreen) this.ports.send(fullScreen(display, true));
    if (this.settings.asleep) this.ports.send({ type: "system", value: { type: "willSleep" } });
    if (this.settings.focused) this.ports.send({ type: "focus", value: true });
  }

  private appearance(): HostEvent {
    const { reduceMotion, increaseContrast, rightToLeft, colorScheme } = this.settings;
    const { locale } = this.ports;
    return {
      type: "appearanceChanged",
      value: { reduceMotion, increaseContrast, locale, rightToLeft, languages: this.languages, colorScheme },
    };
  }

  private update(change: Partial<ControlsView>) {
    this.view = { ...this.view, ...change };
    this.changed(this.view);
  }

  private displaysChanged() {
    const displays = layout(this.screens);
    this.ports.send({ type: "displaysChanged", value: displays });
    this.update({ displays });
    this.drawPicker();
  }

  private displaySetting(): unknown {
    return ["builtIn", "main", "all"].includes(this.display) ? this.display : { id: this.display };
  }

  /** The display choices: built-in, main, each display, and all; a chosen display since removed stays, as on a Mac. */
  private drawPicker() {
    const options = [this.option("builtIn", "Built-in display"), this.option("main", "Main display")];
    for (const { id, preset } of this.screens)
      options.push(this.option(id, `Display ${id.slice("display-".length)}: ${PRESETS[preset].name}`));
    const known = ["builtIn", "main", "all", ...this.screens.map((s) => s.id)];
    if (!known.includes(this.display)) options.push(this.option(this.display, "A removed display: the notch is on the main display"));
    options.push(this.option("all", "All displays"));
    this.picker.replaceChildren(...options);
    this.picker.value = this.display;
  }

  /** A row per display: its preset, full screen, the hotkey on it, and removing it (not the last one). */
  private drawDisplays() {
    const rows = this.screens.map((screen) => {
      const row = this.element("div", "display");
      row.dataset.display = screen.id;
      const preset = this.element("select") as HTMLSelectElement;
      preset.setAttribute("name", "preset");
      for (const [id, { name }] of Object.entries(PRESETS)) preset.append(this.option(id, name));
      preset.value = screen.preset;
      preset.addEventListener("change", () => {
        this.screens = this.screens.map((s) => (s.id === screen.id ? { ...s, preset: preset.value as PresetId } : s));
        this.displaysChanged();
      });
      const remove = this.button("remove", "Remove", () => {
        this.screens = this.screens.filter((s) => s.id !== screen.id);
        this.fullScreen.delete(screen.id);
        this.displaysChanged();
        this.drawDisplays();
      });
      (remove as HTMLButtonElement).disabled = this.screens.length === 1;
      row.append(
        preset,
        this.checkbox("fullScreen", "Full screen", (on) => {
          if (on) this.fullScreen.add(screen.id);
          else this.fullScreen.delete(screen.id);
          this.ports.send(fullScreen(screen.id, on));
        }),
        this.button("hotkey", "Hotkey", () => this.ports.send({ type: "hotkey", value: { display: screen.id } })),
        remove,
      );
      return row;
    });
    this.list.replaceChildren(...rows);
  }

  private element(tag: string, className?: string): HTMLElement {
    const element = this.root.ownerDocument.createElement(tag);
    if (className) element.className = className;
    return element;
  }

  private option(value: string, label: string): HTMLElement {
    const option = this.element("option") as HTMLOptionElement;
    option.value = value;
    option.textContent = label;
    return option;
  }

  private button(name: string, label: string, press: () => void): HTMLElement {
    const button = this.element("button");
    button.setAttribute("type", "button");
    button.setAttribute("name", name);
    button.textContent = label;
    button.addEventListener("click", press);
    return button;
  }

  private checkbox(name: string, label: string, change: (on: boolean) => void): HTMLElement {
    const input = this.element("input") as HTMLInputElement;
    input.type = "checkbox";
    input.name = name;
    input.addEventListener("change", () => change(input.checked));
    return this.labelled("", input, label);
  }

  private labelled(before: string, control: HTMLElement, after = ""): HTMLElement {
    const label = this.element("label");
    label.append(before, control, after);
    return label;
  }
}

const fullScreen = (display: string, on: boolean): HostEvent => ({
  type: "system",
  value: { type: "fullScreenChanged", value: { display, on } },
});
