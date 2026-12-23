import { describe, expect, it } from "vitest";
import { Animator, type FramePort } from "../src/notch/animator.ts";
import type { Shape } from "../src/notch/shape.ts";

/** Animation frames the test steps through, at a fixed time step. */
class FakeFrames implements FramePort {
  private waiting: ((time: number) => void) | undefined;
  time = 0;

  request(run: (time: number) => void) {
    this.waiting = run;
    return () => {
      this.waiting = undefined;
    };
  }

  get pending() {
    return this.waiting !== undefined;
  }

  /** Runs `count` frames `ms` apart, or until none is requested. */
  run(count: number, ms = 1000 / 60) {
    for (let i = 0; i < count && this.waiting; i++) {
      const run = this.waiting;
      this.waiting = undefined;
      this.time += ms;
      run(this.time);
    }
  }
}

const shape = (width: number, extra: Partial<Shape> = {}): Shape => ({ x: 0, y: 0, width, height: 32, top: 0, bottom: 14, ...extra });
const SPRING = { type: "spring", value: { response: 0.38, dampingFraction: 0.82 } } as const;

function setup() {
  const frames = new FakeFrames();
  const drawn: { shape: Shape; fade: number }[] = [];
  const animator = new Animator(frames, (s, fade) => drawn.push({ shape: s, fade }));
  return { frames, drawn, animator, last: () => drawn.at(-1) as { shape: Shape; fade: number } };
}

describe("Animator", () => {
  it("draws the first shape at once", () => {
    const { animator, drawn, frames } = setup();
    animator.show(shape(100), SPRING);
    expect(drawn).toEqual([{ shape: shape(100), fade: 0 }]);
    expect(frames.pending).toBe(false);
  });

  it("jumps without animation", () => {
    const { animator, last, frames } = setup();
    animator.show(shape(100), SPRING);
    animator.show(shape(300), { type: "none" });
    expect(last()).toEqual({ shape: shape(300), fade: 0 });
    expect(frames.pending).toBe(false);
  });

  it("springs to a new shape and settles exactly on it", () => {
    const { animator, drawn, last, frames } = setup();
    animator.show(shape(100), SPRING);
    animator.show(shape(300, { bottom: 32 }), SPRING);
    frames.run(6);
    const midway = last().shape;
    expect(midway.width).toBeGreaterThan(100);
    expect(midway.width).toBeLessThan(300);
    expect(midway.bottom).toBeGreaterThan(14);
    frames.run(600);
    expect(frames.pending).toBe(false);
    expect(last().shape).toEqual(shape(300, { bottom: 32 }));
    // It moved every frame on the way.
    expect(new Set(drawn.map((d) => d.shape.width)).size).toBeGreaterThan(10);
  });

  it("settles in about the time the core expects of the spring", () => {
    const { animator, frames } = setup();
    animator.show(shape(100), SPRING);
    animator.show(shape(300), SPRING);
    let count = 0;
    while (frames.pending && count < 1000) {
      frames.run(1);
      count++;
    }
    // The core's settle time for 0.38 / 0.82 is about 0.56 s: 34 frames at 60 Hz.
    expect(count).toBeGreaterThan(20);
    expect(count).toBeLessThan(45);
  });

  it("a lightly damped spring overshoots", () => {
    const { animator, drawn, frames } = setup();
    animator.show(shape(100), SPRING);
    animator.show(shape(300), { type: "spring", value: { response: 0.4, dampingFraction: 0.5 } });
    frames.run(600);
    expect(Math.max(...drawn.map((d) => d.shape.width))).toBeGreaterThan(300);
  });

  it("retargeting mid-animation keeps the velocity", () => {
    const { animator, last, frames } = setup();
    animator.show(shape(100), SPRING);
    animator.show(shape(300), SPRING);
    frames.run(5);
    const before = last().shape.width;
    // Turn back towards where it started: it still carries on growing for a moment.
    animator.show(shape(100), SPRING);
    frames.run(1);
    expect(last().shape.width).toBeGreaterThan(before);
    frames.run(600);
    expect(last().shape).toEqual(shape(100));
  });

  it("a cross-fade (Reduce Motion) jumps and fades over 150 ms", () => {
    const { animator, last, frames } = setup();
    animator.show(shape(100), SPRING);
    animator.show(shape(300), { type: "crossFade" });
    expect(last()).toEqual({ shape: shape(300), fade: 150 });
    expect(frames.pending).toBe(false);
  });

  it("slow motion stretches springs and fades alike", () => {
    const normal = setup();
    normal.animator.show(shape(100), SPRING);
    normal.animator.show(shape(300), SPRING);
    normal.frames.run(6);
    const slow = setup();
    slow.animator.setSlowMotion(10);
    slow.animator.show(shape(100), SPRING);
    slow.animator.show(shape(300), SPRING);
    slow.frames.run(60);
    expect(slow.last().shape.width).toBeCloseTo(normal.last().shape.width, 0);
    slow.animator.show(shape(100), { type: "crossFade" });
    expect(slow.last().fade).toBe(1500);
  });

  it("the display's frame rate doesn't change the motion", () => {
    const at60 = setup();
    at60.animator.show(shape(100), SPRING);
    at60.animator.show(shape(300), SPRING);
    at60.frames.run(7);
    const at120 = setup();
    at120.animator.show(shape(100), SPRING);
    at120.animator.show(shape(300), SPRING);
    at120.frames.run(1); // the first frame always counts as 1/60 s
    at120.frames.run(12, 1000 / 120);
    expect(at120.last().shape.width).toBeCloseTo(at60.last().shape.width, 0);
  });

  it("a stalled frame counts as at most 1/30 s", () => {
    const stalled = setup();
    stalled.animator.show(shape(100), SPRING);
    stalled.animator.show(shape(300), SPRING);
    stalled.frames.run(1);
    stalled.frames.run(1, 5000);
    const steady = setup();
    steady.animator.show(shape(100), SPRING);
    steady.animator.show(shape(300), SPRING);
    steady.frames.run(1);
    steady.frames.run(1, 1000 / 30);
    expect(stalled.last().shape.width).toBeCloseTo(steady.last().shape.width, 6);
  });

  it("a long pause between frames doesn't make it jump past its target", () => {
    const { animator, last, frames } = setup();
    animator.show(shape(100), SPRING);
    animator.show(shape(300), SPRING);
    frames.run(1, 5000);
    expect(last().shape.width).toBeLessThanOrEqual(300);
    expect(last().shape.width).toBeGreaterThan(100);
  });

  it("jumping mid-spring stops the spring", () => {
    const { animator, last, frames } = setup();
    animator.show(shape(100), SPRING);
    animator.show(shape(300), SPRING);
    frames.run(3);
    animator.show(shape(200), { type: "none" });
    expect(frames.pending).toBe(false);
    expect(last().shape).toEqual(shape(200));
  });

  it("dispose stops it", () => {
    const { animator, frames } = setup();
    animator.show(shape(100), SPRING);
    animator.show(shape(300), SPRING);
    animator.dispose();
    expect(frames.pending).toBe(false);
    setup().animator.dispose();
  });
});
