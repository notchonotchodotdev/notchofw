import type { Permission } from "./protocol.ts";
import type { SimulatorState } from "./store.ts";

/**
 * The permission toggles (spec §16): a box per permission each running plugin declares, checked when granted. A
 * toggle asks the core to grant the plugin what is then checked; the boxes follow what the core says it granted.
 */
export class PermissionToggles {
  private readonly panel: HTMLDetailsElement;
  private readonly body: HTMLElement;
  private readonly grant: (plugin: string, granted: Permission[]) => void;
  /** What the boxes were last drawn from; redrawn only when it changes, so a box keeps focus. */
  private drawn: string | undefined;

  constructor(root: HTMLElement, grant: (plugin: string, granted: Permission[]) => void) {
    const document = root.ownerDocument;
    this.grant = grant;
    this.panel = document.createElement("details");
    this.panel.className = "permissions";
    const summary = document.createElement("summary");
    summary.textContent = "Permissions";
    this.body = document.createElement("div");
    this.panel.append(summary, this.body);
    root.append(this.panel);
  }

  draw(state: SimulatorState) {
    const plugins = Object.values(state.plugins).flatMap(({ id, permissions }) =>
      permissions && permissions.declared.length > 0 ? [{ id, ...permissions }] : [],
    );
    const drawn = JSON.stringify(plugins);
    if (drawn === this.drawn) return;
    this.drawn = drawn;
    const document = this.panel.ownerDocument;
    if (plugins.length === 0) {
      const none = document.createElement("p");
      none.textContent = "No plugin declares a permission.";
      return this.body.replaceChildren(none);
    }
    this.body.replaceChildren(
      ...plugins.map(({ id, declared, granted }) => {
        const set = document.createElement("fieldset");
        const legend = document.createElement("legend");
        legend.textContent = id;
        set.append(legend);
        for (const permission of declared) {
          const label = document.createElement("label");
          const box = document.createElement("input");
          box.type = "checkbox";
          box.value = permission;
          box.dataset.plugin = id;
          box.checked = granted.includes(permission);
          box.addEventListener("change", () => {
            const boxes = Array.from(set.querySelectorAll("input"));
            this.grant(
              id,
              boxes.filter((b) => b.checked).map((b) => b.value as Permission),
            );
          });
          label.append(box, ` ${permission}`);
          set.append(label);
        }
        return set;
      }),
    );
  }
}
