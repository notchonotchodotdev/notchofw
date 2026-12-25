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
  /** What the editor was last drawn from; redrawn only when it changes, so a field keeps focus. */
  private drawn: string | undefined;

  constructor(root: HTMLElement, edit: Edit) {
    const document = root.ownerDocument;
    this.edit = edit;
    const panel = document.createElement("details");
    panel.className = "storage";
    const summary = document.createElement("summary");
    summary.textContent = "Storage";
    this.body = document.createElement("div");
    panel.append(summary, this.body);
    root.append(panel);
  }

  draw(state: SimulatorState) {
    const plugins = Object.values(state.plugins).flatMap(({ id, storage }) => (storage ? [{ id, ...storage }] : []));
    const drawn = JSON.stringify(plugins);
    if (drawn === this.drawn) return;
    this.drawn = drawn;
    const document = this.body.ownerDocument;
    if (plugins.length === 0) {
      const none = document.createElement("p");
      none.textContent = "No plugin declares storage.";
      return this.body.replaceChildren(none);
    }
    this.body.replaceChildren(...plugins.map((plugin) => this.plugin(plugin)));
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
