import { readFileSync } from "node:fs";
import { Window } from "happy-dom";
import { describe, expect, it } from "vitest";

/** An element in the given slot, styled by the page's real stylesheet. */
function styled(slot: string) {
  const window = new Window();
  const { document } = window;
  const style = document.createElement("style");
  style.textContent = readFileSync(new URL("../src/style.css", import.meta.url), "utf8");
  document.head.appendChild(style);
  const el = document.createElement("div");
  el.dataset.slot = slot;
  el.dataset.plugin = "com.example.a";
  document.body.appendChild(el);
  return window.getComputedStyle(el);
}

describe("stylesheet", () => {
  it.each(["Text", "DateText"])("breaks a %s's word that doesn't fit, as SwiftUI does", (type) => {
    const window = new Window();
    const { document } = window;
    const style = document.createElement("style");
    style.textContent = readFileSync(new URL("../src/style.css", import.meta.url), "utf8");
    document.head.appendChild(style);
    const el = document.createElement("span");
    el.dataset.type = type;
    document.body.appendChild(el);
    expect(window.getComputedStyle(el).overflowWrap).toBe("break-word");
  });

  it("puts the expanded slot's root at the top start, no larger than it needs unless it fills", () => {
    expect(styled("expanded").alignItems).toBe("flex-start");
  });

  it.each(["compactLeading", "compactTrailing"])("clips the %s slot to its box (§10.5)", (slot) => {
    expect(styled(slot).overflow).toBe("hidden");
  });

  it("lets a notch take the pointer only while it is over the shape, as the host's click-through does (§9.1)", () => {
    const window = new Window();
    const { document } = window;
    const style = document.createElement("style");
    style.textContent = readFileSync(new URL("../src/style.css", import.meta.url), "utf8");
    document.head.appendChild(style);
    const notch = document.createElement("div");
    notch.className = "notch";
    document.body.appendChild(notch);
    expect(window.getComputedStyle(notch).pointerEvents).toBe("none");
    notch.toggleAttribute("data-over", true);
    expect(window.getComputedStyle(notch).pointerEvents).toBe("auto");
  });

  it.each([
    ["width", "flexGrow", "1"],
    ["height", "alignSelf", "stretch"],
    ["width height", "alignSelf", "stretch"],
  ] as const)("lets a root that fills its %s take its slot's (docs/parity.md)", (fills, property, value) => {
    const window = new Window();
    const { document } = window;
    const style = document.createElement("style");
    style.textContent = readFileSync(new URL("../src/style.css", import.meta.url), "utf8");
    document.head.appendChild(style);
    const slot = document.createElement("div");
    slot.dataset.slot = "expanded";
    const root = document.createElement("div");
    root.dataset.fills = fills;
    slot.appendChild(root);
    document.body.appendChild(slot);
    expect(window.getComputedStyle(root)[property]).toBe(value);
  });
});
