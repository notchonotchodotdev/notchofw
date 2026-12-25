import type { Node, RenderFrame, StateFrame } from "../src/protocol.ts";

export const text = (value: string): Node => ({ type: "Text", props: { value } });

export const render = (seq: number, slots: RenderFrame["slots"], plugin = "dev.notcho.demo"): RenderFrame => ({
  seq,
  plugin,
  revision: seq,
  slots,
});

export const state = (
  seq: number,
  type: "idle" | "peek" | "hidden" = "idle",
  display = "built-in",
  visible: StateFrame["visible"] = { compact: null, page: null, pages: [] },
): StateFrame => ({
  seq,
  state: { type },
  display,
  frame: { x: 662, y: 0, width: 188, height: 32 },
  animation: { type: "none" },
  appearance: {},
  visible,
});

export const envelope = (type: string, payload: unknown) => ({ v: 1, type, payload });
