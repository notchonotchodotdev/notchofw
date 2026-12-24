import { store } from "@notcho/sdk";
import { describe, expect, it } from "vitest";
import { CHECK_MS, focusSession } from "../src/session.ts";
import { initial, type Timer } from "../src/timer.ts";

const MINUTE = 60_000;

/** A fake clock: the wall time, and the one timer the session may have armed. */
function setup(stored: unknown = initial) {
  const timers: { ms: number; run: () => void; cancelled: boolean }[] = [];
  const clock = {
    wall: 0,
    now: () => clock.wall,
    after(ms: number, run: () => void) {
      const timer = { ms, run, cancelled: false };
      timers.push(timer);
      return () => {
        timer.cancelled = true;
      };
    },
  };
  const state = store<Timer>(stored as Timer);
  const session = focusSession(state, clock);
  const armed = () => timers.filter((timer) => !timer.cancelled);
  /** Lets the armed timer fire, `ms` after it was armed. */
  const fire = () => {
    const [timer] = armed();
    if (timer === undefined) throw new Error("no timer armed");
    clock.wall += timer.ms;
    timer.cancelled = true;
    timer.run();
  };
  return { clock, state, session, armed, fire };
}

describe("the Focus session (the timer model in a store, kept by a timer)", () => {
  it("checks the wall clock every second at most while running, and stops checking when stopped", () => {
    expect(CHECK_MS).toBe(1000);
    const { state, session, armed, fire } = setup();
    session.start();
    expect(state.get()).toEqual({ ...initial, endsAt: 25 * MINUTE });
    expect(armed().map(({ ms }) => ms)).toEqual([1000]);
    fire();
    expect(armed().map(({ ms }) => ms)).toEqual([1000]);
    session.pause();
    expect(state.get()).toEqual({ ...initial, remaining: 25 * MINUTE - 1000 });
    expect(armed()).toEqual([]);
  });

  it("arms the last check for exactly the time left", () => {
    const { clock, state, session, armed, fire } = setup();
    session.start();
    clock.wall = 25 * MINUTE - 1300;
    fire(); // a check that came late, as after a sleep: 300 ms are left
    expect(armed().map(({ ms }) => ms)).toEqual([300]);
    fire();
    expect(state.get()).toMatchObject({ phase: "shortBreak", endsAt: null });
    expect(armed()).toEqual([]);
  });

  it("finishes the phase at the first check past its end: a sleep across the end completes on wake", () => {
    const { clock, state, session, fire } = setup();
    session.start();
    clock.wall = 90 * MINUTE;
    fire();
    expect(state.get()).toEqual({ phase: "shortBreak", cycle: 1, endsAt: null, remaining: 5 * MINUTE });
  });

  it("follows the wall clock: moved past the end, the next check finishes the phase", () => {
    const { clock, state, session, fire } = setup();
    session.start();
    clock.wall = 2 * 60 * MINUTE;
    fire();
    expect(state.get().phase).toBe("shortBreak");
  });

  it("follows the wall clock: moved back, the phase runs to the end it shows", () => {
    const { clock, state, session, armed, fire } = setup();
    session.start();
    clock.wall = -10 * MINUTE;
    fire();
    expect(state.get()).toMatchObject({ phase: "work", endsAt: 25 * MINUTE });
    expect(armed().map(({ ms }) => ms)).toEqual([1000]);
  });

  it("skips and resets, stopping the checks", () => {
    const { state, session, armed } = setup();
    session.start();
    session.skip();
    expect(state.get()).toEqual({ phase: "shortBreak", cycle: 1, endsAt: null, remaining: 5 * MINUTE });
    expect(armed()).toEqual([]);
    session.start();
    session.reset();
    expect(state.get()).toBe(initial);
    expect(armed()).toEqual([]);
  });

  it("brings the time up to date before an action: pausing past the end finishes the phase, once", () => {
    const { clock, state, session } = setup();
    session.start();
    clock.wall = 30 * MINUTE;
    session.pause();
    expect(state.get()).toEqual({ phase: "shortBreak", cycle: 1, endsAt: null, remaining: 5 * MINUTE });
  });

  it("sync resumes a stored running session, finishing it if its end has passed", () => {
    const running = setup({ ...initial, endsAt: 10 * MINUTE });
    running.session.sync();
    expect(running.state.get()).toEqual({ ...initial, endsAt: 10 * MINUTE });
    expect(running.armed().map(({ ms }) => ms)).toEqual([1000]);

    const overdue = setup({ ...initial, endsAt: -1 });
    overdue.session.sync();
    expect(overdue.state.get().phase).toBe("shortBreak");
    expect(overdue.armed()).toEqual([]);
  });

  it("sync replaces a stored value that isn't a timer", () => {
    const { state, session, armed } = setup({ phase: "nap" });
    session.sync();
    expect(state.get()).toBe(initial);
    expect(armed()).toEqual([]);
  });
});
