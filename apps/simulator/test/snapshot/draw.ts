import type { Node } from "../../src/protocol.ts";
import { Renderer } from "../../src/render/renderer.ts";
import { FakeTimers } from "../fakes.ts";

// The page the render snapshots draw each corpus tree in (spec §17): as the SwiftUI snapshots do, the tree at the top
// left of a black box the slot's size, at the same fixed time, so the two renderers' images compare. The box is a slot,
// so a root that fills takes its width or height, as SwiftUI offers the root the slot's size.
const SIZES = { expanded: [320, 120], compact: [84, 32] } as const;
const NOW = 45_296_000;

declare global {
  interface Window {
    draw(tree: Node, slot: string, rightToLeft: boolean): void;
  }
}

window.draw = (tree, slot, rightToLeft) => {
  const box = document.getElementById("box") as HTMLElement;
  const [width, height] = SIZES[slot === "expanded" ? "expanded" : "compact"];
  Object.assign(box.style, { width: `${width}px`, height: `${height}px` });
  box.dataset.slot = slot;
  const renderer = new Renderer(box, {
    send: () => {},
    timers: new FakeTimers(),
    now: () => NOW,
    locale: { locale: "en-US", timeZone: "UTC" },
  });
  renderer.setRightToLeft(rightToLeft);
  renderer.render(tree, 1);
};
