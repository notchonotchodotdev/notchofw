import type { PluginStorage } from "./protocol.ts";
import type { SimulatorState } from "./store.ts";

/** Stores `value` (JSON text) under `key` in a plugin's storage, or deletes the key without one. */
export type Edit = (plugin: string, key: string, value?: string) => void;

/**
 * The storage editor (spec §16): each running plugin's stored values as JSON, each editable or deletable, and a key to
 * add. The core checks an edit (JSON, quota) and reloads the plugin to read it; a refusal shows here with the old values.
 */
export class StorageEditor {
  private readonly body: HTMLElement;
  private readonly edit: Edit;
  /** Each plugin's fieldset and the values it was drawn from; only a plugin whose values changed is redrawn, so a
   * field being edited in another keeps its text and focus. */
  private drawn = new Map<string, { from: string; set: HTMLFieldSetElement }>();
  private readonly none: HTMLElement;

  constructor(root: HTMLElement, edit: Edit) {
    const document = root.ownerDocument;
    this.edit = edit;
    const panel = document.createElement("details");
    panel.className = "storage";
    const summary = document.createElement("summary");
    summary.textContent = "Storage";
    this.body = document.createElement("div");
    this.none = document.createElement("p");
    this.none.textContent = "No plugin declares storage.";
    panel.append(summary, this.body);
    root.append(panel);
  }

  draw(state: SimulatorState) {
    const plugins = Object.values(state.plugins).flatMap(({ id, storage }) => (storage ? [{ id, ...storage }] : []));
    const drawn = new Map(
      plugins.map((plugin) => {
        const from = JSON.stringify(plugin);
        const old = this.drawn.get(plugin.id);
        return [plugin.id, old?.from === from ? old : { from, set: this.plugin(plugin) }];
      }),
    );
    this.drawn = drawn;
    const sets: HTMLElement[] = drawn.size === 0 ? [this.none] : Array.from(drawn.values(), ({ set }) => set);
    // Moving a node blurs it, so the ones kept stay where they are: the rest go, and new ones go in around them.
    for (const child of Array.from(this.body.children)) if (!sets.includes(child as HTMLElement)) child.remove();
    sets.forEach((set, at) => {
      const there = this.body.children[at];
      if (there !== set) this.body.insertBefore(set, there ?? null);
    });
  }

  private plugin({ id, values, refused }: Omit<PluginStorage, "plugin"> & { id: string }) {
    const document = this.body.ownerDocument;
    const set = document.createElement("fieldset");
    const legend = document.createElement("legend");
    legend.textContent = id;
    set.append(legend);
    for (const [key, value] of Object.entries(values)) {
      const input = field(document, "value", JSON.stringify(value));
      const label = document.createElement("label");
      label.textContent = key;
      label.append(input);
      const remove = button(document, "Delete");
      remove.type = "button";
      remove.className = "delete";
      remove.addEventListener("click", () => this.edit(id, key));
      const form = this.form(() => this.edit(id, key, input.value));
      form.dataset.key = key;
      form.append(label, button(document, "Set"), remove);
      set.append(form);
    }
    const key = field(document, "key", "");
    key.placeholder = "key";
    const value = field(document, "value", "");
    value.placeholder = "JSON value";
    const add = this.form(() => this.edit(id, key.value, value.value));
    add.className = "add";
    add.append(key, value, button(document, "Add"));
    set.append(add);
    if (refused !== undefined) {
      const alert = document.createElement("p");
      alert.setAttribute("role", "alert");
      alert.textContent = refused;
      set.append(alert);
    }
    return set;
  }

  private form(submit: () => void) {
    const form = this.body.ownerDocument.createElement("form");
    form.addEventListener("submit", (event) => {
      event.preventDefault();
      submit();
    });
    return form;
  }
}

function field(document: Document, name: string, value: string) {
  const input = document.createElement("input");
  input.name = name;
  input.value = value;
  return input;
}

/** A button, which submits its form unless its type says otherwise. */
function button(document: Document, text: string) {
  const element = document.createElement("button");
  element.textContent = text;
  return element;
}
