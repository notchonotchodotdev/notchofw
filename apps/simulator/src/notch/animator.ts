import type { Animation } from "../protocol.ts";
import type { Shape } from "./shape.ts";

/** Calls `run` at the next display frame with its time in ms (`requestAnimationFrame`); returns a cancel. */
export interface FramePort {
  request(run: (time: number) => void): () => void;
}

/** Reduce Motion's cross-fade (§8.2). */
export const CROSS_FADE_MS = 150;
/** The longest step one frame takes, so a stalled tab resumes smoothly instead of leaping. */
const MAX_STEP_S = 1 / 30;
/** Integration step: small enough to stay stable for the stiffest spring the core allows (0.1 s). */
const SUBSTEP_S = 1 / 600;
/** Within this many points of its target, and slower than this per second, an axis has settled. */
const SETTLED = 0.1;

const AXES = ["x", "y", "width", "height", "top", "bottom"] as const;

/**
 * Moves the drawn notch to each shape the core asks for, with the animation it names (§8.2, §15.5). A spring is
 * a damped harmonic oscillator per axis with SwiftUI's parameters: stiffness (2π / response)², damping 4πζ / response.
 * A new target mid-spring keeps each axis's velocity. Slow motion divides time by its factor.
 */
export class Animator {
  private readonly frames: FramePort;
  private readonly draw: (shape: Shape, fadeMs: number) => void;
  private current: Shape | undefined;
  /** Where the spring is heading, and how stiff and damped it is. */
  private motion: { target: Shape; stiffness: number; damping: number } | undefined;
  private velocity = {} as Record<keyof Shape, number>;
  private slow = 1;
  private cancel: (() => void) | undefined;
  private lastTime: number | undefined;

  constructor(frames: FramePort, draw: (shape: Shape, fadeMs: number) => void) {
    this.frames = frames;
    this.draw = draw;
  }

  /** Slows every animation down by `factor` (1 is real time). */
  setSlowMotion(factor: number) {
    this.slow = factor;
  }

  show(shape: Shape, animation: Animation) {
    if (!this.current || animation.type !== "spring") {
      this.jump(shape, animation.type === "crossFade" && this.current ? CROSS_FADE_MS * this.slow : 0);
      return;
    }
    const { response, dampingFraction } = animation.value;
    this.motion = { target: shape, stiffness: ((2 * Math.PI) / response) ** 2, damping: (4 * Math.PI * dampingFraction) / response };
    this.cancel ??= this.frames.request((time) => this.frame(time));
  }

  dispose() {
    this.stop();
  }

  private jump(shape: Shape, fadeMs: number) {
    this.stop();
    this.current = shape;
    this.draw(shape, fadeMs);
  }

  private stop() {
    this.cancel?.();
    this.cancel = this.lastTime = undefined;
    for (const axis of AXES) this.velocity[axis] = 0;
  }

  private frame(time: number) {
    const elapsed = this.lastTime === undefined ? 1 / 60 : (time - this.lastTime) / 1000;
    this.lastTime = time;
    const current = { ...(this.current as Shape) };
    const { target, stiffness, damping } = this.motion as NonNullable<Animator["motion"]>;
    const span = Math.min(elapsed, MAX_STEP_S) / this.slow;
    const steps = Math.ceil(span / SUBSTEP_S);
    let settled = true;
    for (const axis of AXES) {
      let [value, velocity] = [current[axis], this.velocity[axis]];
      for (let i = 0; i < steps; i++) {
        velocity += (-stiffness * (value - target[axis]) - damping * velocity) * (span / steps);
        value += velocity * (span / steps);
      }
      const done = Math.abs(value - target[axis]) < SETTLED && Math.abs(velocity) < SETTLED;
      current[axis] = done ? target[axis] : value;
      this.velocity[axis] = done ? 0 : velocity;
      settled &&= done;
    }
    this.current = current;
    this.draw(current, 0);
    this.cancel = undefined;
    if (settled) this.lastTime = undefined;
    else this.cancel = this.frames.request((t) => this.frame(t));
  }
}
