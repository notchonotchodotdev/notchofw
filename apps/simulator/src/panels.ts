import type { Locale } from "./render/format.ts";
import type { Moment, SimulatorState } from "./store.ts";

/**
 * The state panel and the event log with time travel (spec §16). The state shows each display's notch and each
 * plugin's trees as JSON; each logged message is a button that shows the picture right after it, until Live. It is
 * drawn only while open, since frames can arrive at 60 per second.
 */
export class Panels {
  private readonly panel: HTMLDetailsElement;
  private readonly travel: HTMLElement;
  private readonly when: HTMLElement;
  private readonly state: HTMLElement;
  private readonly events: HTMLElement;
  private readonly time: Intl.DateTimeFormat;
  private readonly go: (moment: Moment | undefined) => void;
  private last: Parameters<Panels["draw"]> | undefined;

  /** `go` shows a moment's picture, or the live one for undefined. */
  constructor(root: HTMLElement, locale: Locale, go: (moment: Moment | undefined) => void) {
    const document = root.ownerDocument;
    this.go = go;
    this.time = new Intl.DateTimeFormat(locale.locale, {
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
      fractionalSecondDigits: 3,
      hourCycle: "h23",
      timeZone: locale.timeZone,
    });
    this.panel = document.createElement("details");
    this.panel.className = "panels";
    const summary = document.createElement("summary");
    summary.textContent = "State and events";
    this.travel = document.createElement("p");
    this.travel.className = "travel";
    this.when = document.createElement("time");
    const live = document.createElement("button");
    live.setAttribute("type", "button");
    live.textContent = "Live";
    live.addEventListener("click", () => this.go(undefined));
    this.travel.append("Showing ", this.when, " ", live);
    this.state = document.createElement("pre");
    this.state.className = "state";
    this.events = document.createElement("ol");
    this.events.className = "events";
    this.panel.append(summary, this.travel, this.state, this.events);
    this.panel.addEventListener("toggle", () => this.last && this.draw(...this.last));
    root.append(this.panel);
  }

  /** Shows `state`, the picture drawn, and the log; `travelling` is the moment shown, if not live. */
  draw(state: SimulatorState, moments: readonly Moment[], travelling: Moment | undefined) {
    this.last = [state, moments, travelling];
    this.travel.hidden = travelling === undefined;
    if (!this.panel.open) return;
    if (travelling) this.when.textContent = this.time.format(travelling.at);
    const notches = Object.fromEntries(
      Object.entries(state.notches).map(([display, { state, frame, visible }]) => [display, { state, frame, visible }]),
    );
    this.state.textContent = JSON.stringify({ notches, plugins: state.plugins }, null, 2);
    this.events.replaceChildren(
      ...moments.map((moment) => {
        const entry = this.panel.ownerDocument.createElement("li");
        const button = this.panel.ownerDocument.createElement("button");
        button.setAttribute("type", "button");
        button.textContent = [this.time.format(moment.at), moment.type, moment.subject].filter(Boolean).join(" ");
        if (moment === travelling) button.setAttribute("aria-current", "true");
        button.addEventListener("click", () => this.go(moment));
        entry.append(button);
        return entry;
      }),
    );
  }
}
