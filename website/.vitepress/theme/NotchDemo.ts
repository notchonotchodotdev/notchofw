// A browser preview of how notcho behaves on each kind of screen (spec §15.3). It mimics the planned
// hosts with a few sample plugins; the real simulator (M11) will run actual plugins.
import { computed, defineComponent, h, onMounted, onUnmounted, ref, type VNode } from "vue";

type Bar = "mac" | "windows" | "linux";

interface Screen {
  id: string;
  label: string;
  note: string;
  /** A hardware notch: the shape sits on it. Otherwise notcho draws an island at the top centre. */
  notch: boolean;
  bar: Bar;
}

const SCREENS: readonly Screen[] = [
  { id: "notch", label: "MacBook with a notch", note: "notcho sits on the hardware notch. notcho 1.0.", notch: true, bar: "mac" },
  {
    id: "mac",
    label: "Older MacBook or external display",
    note: "No notch? notcho draws a faux notch, an island at the top centre, on any Mac display. notcho 1.0.",
    notch: false,
    bar: "mac",
  },
  {
    id: "windows",
    label: "Windows",
    note: "The same island floats at the top of the screen. Planned for notcho 1.1.",
    notch: false,
    bar: "windows",
  },
  {
    id: "linux",
    label: "Linux",
    note: "The same island, on Wayland (layer-shell) or X11 with GTK 4. Planned for notcho 1.2.",
    notch: false,
    bar: "linux",
  },
];

type PluginId = "timer" | "music" | "build" | "none";

const PLUGINS: readonly { id: PluginId; label: string }[] = [
  { id: "timer", label: "Focus timer" },
  { id: "music", label: "Now playing" },
  { id: "build", label: "Build status" },
  { id: "none", label: "No plugin" },
];

const TIMER_START = 25 * 60;
const SONG_LENGTH = 214;
const BUILD_STEPS = ["Install", "Lint", "Test", "Deploy"];

const clock = (seconds: number) => `${Math.floor(seconds / 60)}:${String(Math.floor(seconds % 60)).padStart(2, "0")}`;

const button = (label: string, onClick: () => void, text = label) =>
  h("button", { type: "button", class: "nd-control", "aria-label": label, onClick }, text);

export default defineComponent({
  name: "NotchDemo",
  setup() {
    const screen = ref<Screen>(SCREENS[0] as Screen);
    const plugin = ref<PluginId>("timer");
    const hovered = ref(false);
    const pinned = ref(false);
    const expanded = computed(() => plugin.value !== "none" && (hovered.value || pinned.value));

    const timerLeft = ref(TIMER_START);
    const timerRunning = ref(true);
    const songAt = ref(48);
    const playing = ref(true);
    const buildStep = ref(0);
    const now = ref(new Date());

    let tick: ReturnType<typeof setInterval> | undefined;
    onMounted(() => {
      tick = setInterval(() => {
        now.value = new Date();
        if (timerRunning.value && timerLeft.value > 0) timerLeft.value -= 1;
        if (playing.value) songAt.value = (songAt.value + 1) % SONG_LENGTH;
        // Three seconds a step, then six seconds of "passed" before the next run starts.
        buildStep.value = (buildStep.value + 1) % (BUILD_STEPS.length * 3 + 6);
      }, 1000);
    });
    onUnmounted(() => clearInterval(tick));

    /** Index of the step that is running, or the step count once the build has passed. */
    const runningStep = computed(() => Math.min(Math.floor(buildStep.value / 3), BUILD_STEPS.length));

    const compact = (): [VNode | string, VNode | string] => {
      switch (plugin.value) {
        case "timer":
          return [h("span", { class: "nd-icon" }, "◷"), clock(timerLeft.value)];
        case "music":
          return [h("span", { class: ["nd-bars", { "nd-paused": !playing.value }] }, [h("i"), h("i"), h("i")]), clock(songAt.value)];
        case "build":
          return runningStep.value < BUILD_STEPS.length
            ? [h("span", { class: "nd-dot nd-running" }), `#128 · ${BUILD_STEPS[runningStep.value]}`]
            : [h("span", { class: "nd-dot nd-passed" }), "#128 passed"];
        default:
          return ["", ""];
      }
    };

    const expandedView = (): VNode => {
      switch (plugin.value) {
        case "timer":
          return h("div", { class: "nd-expanded" }, [
            h("div", { class: "nd-caption" }, "Focus · session 2 of 4"),
            h("div", { class: "nd-big" }, clock(timerLeft.value)),
            h("div", { class: "nd-row" }, [
              button(timerRunning.value ? "Pause" : "Start", () => {
                timerRunning.value = !timerRunning.value;
              }),
              button("Reset", () => {
                timerLeft.value = TIMER_START;
              }),
              button(
                "Add a minute",
                () => {
                  timerLeft.value += 60;
                },
                "+1 min",
              ),
            ]),
          ]);
        case "music":
          return h("div", { class: "nd-expanded" }, [
            h("div", { class: "nd-song" }, [
              h("div", { class: "nd-cover" }),
              h("div", [h("strong", "Night Drive"), h("div", { class: "nd-caption" }, "Lumen · Neon Hours")]),
            ]),
            h(
              "div",
              {
                class: "nd-progress",
                role: "progressbar",
                "aria-valuemin": 0,
                "aria-valuemax": SONG_LENGTH,
                "aria-valuenow": songAt.value,
              },
              [h("span", { style: { width: `${(songAt.value / SONG_LENGTH) * 100}%` } })],
            ),
            h("div", { class: "nd-row" }, [
              button(
                "Previous",
                () => {
                  songAt.value = 0;
                },
                "⏮",
              ),
              button(
                playing.value ? "Pause" : "Play",
                () => {
                  playing.value = !playing.value;
                },
                playing.value ? "⏸" : "▶",
              ),
              button(
                "Next",
                () => {
                  songAt.value = SONG_LENGTH - 5;
                },
                "⏭",
              ),
            ]),
          ]);
        default:
          return h("div", { class: "nd-expanded" }, [
            h("div", { class: "nd-caption" }, "notchofw · main · build #128"),
            h(
              "ul",
              { class: "nd-steps" },
              BUILD_STEPS.map((step, i) =>
                h("li", { class: i < runningStep.value ? "nd-done" : i === runningStep.value ? "nd-now" : "" }, [
                  h("span", { class: "nd-dot" }),
                  step,
                ]),
              ),
            ),
            h("div", { class: "nd-row" }, [
              button("Run again", () => {
                buildStep.value = 0;
              }),
            ]),
          ]);
      }
    };

    const topBar = (): VNode => {
      const time = now.value.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
      switch (screen.value.bar) {
        case "mac":
          return h("div", { class: "nd-menubar" }, [h("span", [h("b", ""), " Finder  File  Edit  View  Go"]), h("span", `Wi-Fi  ${time}`)]);
        case "linux":
          return h("div", { class: "nd-menubar nd-gnome" }, [h("span", "Activities"), h("span", `${time}  ⏻`)]);
        default:
          return h("div");
      }
    };

    const toggle = () => {
      pinned.value = !pinned.value;
      if (!pinned.value) hovered.value = false;
    };

    return () => {
      const [leading, trailing] = compact();
      const s = screen.value;
      const notch = h(
        "div",
        {
          class: ["nd-notch", s.notch ? "nd-hardware" : "nd-island", { "nd-open": expanded.value, "nd-empty": plugin.value === "none" }],
          role: "button",
          tabindex: 0,
          "aria-expanded": expanded.value,
          "aria-label": "Notch: hover, click or press Enter to expand",
          onMouseenter: () => {
            hovered.value = true;
          },
          onMouseleave: () => {
            hovered.value = false;
          },
          onClick: (event: MouseEvent) => {
            if (!(event.target as HTMLElement).closest(".nd-control")) toggle();
          },
          onKeydown: (event: KeyboardEvent) => {
            if (event.target !== event.currentTarget) return;
            if (event.key === "Enter" || event.key === " ") {
              event.preventDefault();
              toggle();
            } else if (event.key === "Escape") {
              pinned.value = false;
              hovered.value = false;
            }
          },
        },
        [
          h("div", { class: "nd-compact" }, [
            h("span", { class: "nd-slot" }, [leading]),
            h("span", { class: "nd-cutout" }),
            h("span", { class: "nd-slot nd-trailing" }, [trailing]),
          ]),
          expanded.value ? expandedView() : null,
        ],
      );

      return h("div", { class: "nd" }, [
        h(
          "div",
          { class: "nd-tabs", role: "tablist", "aria-label": "Screen" },
          SCREENS.map((option) =>
            h(
              "button",
              {
                type: "button",
                role: "tab",
                "aria-selected": option.id === s.id,
                class: { "nd-active": option.id === s.id },
                onClick: () => {
                  screen.value = option;
                },
              },
              option.label,
            ),
          ),
        ),
        h("div", { class: ["nd-screen", `nd-${s.bar}`] }, [
          topBar(),
          notch,
          s.bar === "windows"
            ? h("div", { class: "nd-taskbar" }, [
                h("span", "⊞  ⌕  ▭  ◫"),
                h("span", now.value.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })),
              ])
            : null,
        ]),
        h("p", { class: "nd-note" }, s.note),
        h(
          "div",
          { class: "nd-plugins", role: "radiogroup", "aria-label": "Plugin" },
          PLUGINS.map((option) =>
            h(
              "button",
              {
                type: "button",
                role: "radio",
                "aria-checked": plugin.value === option.id,
                class: { "nd-active": plugin.value === option.id },
                onClick: () => {
                  plugin.value = option.id;
                },
              },
              option.label,
            ),
          ),
        ),
        h(
          "p",
          { class: "nd-disclaimer" },
          "Hover or click the notch, or tab to it and press Enter. This is a browser mock-up of the planned behaviour, written from the specification; the real simulator will run actual plugins.",
        ),
      ]);
    };
  },
});
