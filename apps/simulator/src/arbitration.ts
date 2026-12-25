import type { AlertDecision, AlertReason, Arbitration, CompactOwnership } from "./protocol.ts";

/** Each reason an alert was refused or waits, as the panel says it (§9.4 rule 8). */
function why(reason: AlertReason): string {
  switch (reason.type) {
    case "notLoaded":
      return "it isn't loaded";
    case "noPage":
      return "it has no page";
    case "tooSoon":
      return "its last alert was under 30 s ago";
    case "alreadyQueued":
      return "another of its alerts is queued";
    case "expired":
      return "it waited 60 s";
    case "revoked":
      return "notch.alert was revoked";
    case "belowOwner":
      return `it is below the compact owner, ${reason.value}`;
    case "notchBusy":
      return "the panel is open, opening, collapsing or hidden";
    case "userPointing":
      return "the pointer is over the notch";
    case "outRanked":
      return `${reason.value} comes first`;
    case "firstFrame":
      return "it hasn't sent its first frame";
  }
}

function compact(ownership: CompactOwnership): string {
  switch (ownership.type) {
    case "owner":
      return "owns the compact slots";
    case "inactive":
      return "isn't active";
    case "outRanked":
      return `${ownership.value} owns the compact slots`;
  }
}

function alert(decision: AlertDecision): string {
  switch (decision.type) {
    case "shown":
      return "its alert showed";
    case "refused":
      return `its alert was refused: ${why(decision.value)}`;
    case "waiting":
      return `its alert waits: ${why(decision.value)}`;
  }
}

/** The arbitration panel (spec §16): for each plugin, by priority, why it does or doesn't own the compact slots and how its latest alert went. */
export class ArbitrationPanel {
  private readonly list: HTMLUListElement;
  /** The arbitration last drawn; redrawn only when it changes. */
  private drawn: Arbitration | null | undefined;

  constructor(root: HTMLElement) {
    const document = root.ownerDocument;
    const panel = document.createElement("details");
    panel.className = "arbitration";
    const summary = document.createElement("summary");
    summary.textContent = "Arbitration";
    this.list = document.createElement("ul");
    panel.append(summary, this.list);
    root.append(panel);
  }

  draw(arbitration: Arbitration | null) {
    if (arbitration === this.drawn) return;
    this.drawn = arbitration;
    const document = this.list.ownerDocument;
    this.list.replaceChildren(
      ...(arbitration?.plugins ?? []).map((plugin) => {
        const entry = document.createElement("li");
        const said = [compact(plugin.compact), ...(plugin.alert ? [alert(plugin.alert)] : [])];
        entry.textContent = `${plugin.plugin}: ${said.join("; ")}`;
        return entry;
      }),
    );
  }
}
