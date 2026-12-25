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

  /** A marquee text and its moving track, styled by the page's stylesheet, in a root of `dir`. */
  function marquee(dir: string, scrolling: boolean, reduceMotion = false) {
    const window = new Window({ settings: { device: { prefersReducedMotion: reduceMotion ? "reduce" : "no-preference" } } });
    const { document } = window;
    const style = document.createElement("style");
    style.textContent = readFileSync(new URL("../src/style.css", import.meta.url), "utf8");
    document.head.appendChild(style);
    const root = document.createElement("div");
    root.setAttribute("dir", dir);
    const el = document.createElement("span");
    el.dataset.type = "Text";
    el.dataset.marquee = scrolling ? "scrolling" : "still";
    const track = document.createElement("span");
    track.className = "marquee";
    const copy = document.createElement("span");
    copy.setAttribute("aria-hidden", "true");
    track.append(document.createElement("span"), copy);
    el.append(track);
    root.append(el);
    document.body.append(root);
    const css = (element: unknown) => window.getComputedStyle(element as never);
    return { el: css(el), track: css(track), copy: css(copy) };
  }

  it("keeps a marquee text on one clipped line, its copy shown only while it scrolls (§10.5)", () => {
    const still = marquee("ltr", false);
    expect([still.el.whiteSpace, still.el.overflow, still.copy.display]).toEqual(["nowrap", "hidden", "none"]);
    expect(still.track.animationName).toBe("");
    const scrolling = marquee("ltr", true);
    expect([scrolling.copy.display, scrolling.track.animationName]).toEqual(["inline", "marquee"]);
    expect(scrolling.el.getPropertyValue("--marquee-direction")).toBe("-1");
  });

  it("keeps a marquee still and truncated under Reduce Motion", () => {
    const still = marquee("ltr", true, true);
    expect([still.track.animationName, still.track.display, still.copy.display, still.el.textOverflow]).toEqual([
      "none",
      "inline",
      "none",
      "ellipsis",
    ]);
  });

  it.each([
    ["compact", true],
    ["expanding", false],
    ["expanded", false],
  ])("pauses a marquee in the expanded slot while the notch is %s: %s", (state, paused) => {
    const window = new Window();
    const { document } = window;
    const style = document.createElement("style");
    style.textContent = readFileSync(new URL("../src/style.css", import.meta.url), "utf8");
    document.head.appendChild(style);
    document.body.innerHTML = `<div class="notch" data-state="${state}"><div data-slot="expanded" data-plugin="p"><span data-marquee="scrolling"><span class="marquee"></span></span></div></div>`;
    const track = document.querySelector(".marquee") as unknown as Element;
    expect(window.getComputedStyle(track as never).animationPlayState === "paused").toBe(paused);
  });

  it("moves a marquee toward the right in a right-to-left language", () => {
    expect(marquee("rtl", true).el.getPropertyValue("--marquee-direction")).toBe("1");
  });
});
