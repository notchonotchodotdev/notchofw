import type { NetworkExchange } from "./protocol.ts";

/** The network log (spec §16): the latest fetches plugins made, each with its request, its status or error and its time. */
export class NetworkLog {
  private readonly list: HTMLOListElement;
  /** The log last drawn; redrawn only when it changes. */
  private drawn: readonly NetworkExchange[] | undefined;

  constructor(root: HTMLElement) {
    const document = root.ownerDocument;
    const panel = document.createElement("details");
    panel.className = "network";
    const summary = document.createElement("summary");
    summary.textContent = "Network";
    this.list = document.createElement("ol");
    panel.append(summary, this.list);
    root.append(panel);
  }

  draw(network: readonly NetworkExchange[]) {
    if (network === this.drawn) return;
    this.drawn = network;
    const document = this.list.ownerDocument;
    this.list.replaceChildren(
      ...network.map(({ plugin, method, url, status, error, ms }) => {
        const entry = document.createElement("li");
        if (error !== undefined) entry.dataset.failed = "";
        entry.textContent = `${plugin} ${method} ${url} ${status ?? error} ${ms} ms`;
        return entry;
      }),
    );
  }
}
