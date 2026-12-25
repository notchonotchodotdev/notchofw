import { type Store, store } from "@notcho/sdk";
import { describe, expect, it } from "vitest";
import { CHECK_MS, focusSession, JUMP_MS } from "../src/session.ts";
import { DEFAULT_LENGTHS, initial, type Lengths, type Timer } from "../src/timer.ts";

const MINUTE = 60_000;

/** A fake clock: the wall time, the monotonic time (which counts sleep and ignores clock changes), and the one timer
 * the session may have armed. `pass` lets time go by (awake or asleep), `setWall` moves only the wall clock. */
function setup(stored: unknown = initial) {
  const timers: { ms: number; run: () => void; cancelled: boolean }[] = [];
  const clock = {
    wall: 0,
    mono: 5000,
    now: () => clock.wall,
    monotonic: () => clock.mono,
    pass(toWall: number) {
      clock.mono += toWall - clock.wall;
      clock.wall = toWall;
    },
    setWall(to: number) {
      clock.wall = to;
    },
    after(ms: number, run: () => void) {
      const timer = { ms, run, cancelled: false };
      timers.push(timer);
      return () => {
        timer.cancelled = true;
      };
    },
  };
  const state = store<Timer>(stored as Timer);
  const done = store<unknown>(false);
  const alerts: number[] = [];
  const settings = { lengths: DEFAULT_LENGTHS as Lengths };
  const session = focusSession(state, () => settings.lengths, clock, {
    done: done as Store<boolean>,
    alert: () => alerts.push(clock.wall),
  });
  const armed = () => timers.filter((timer) => !timer.cancelled);
  /** Lets the armed timer fire, `ms` after it was armed. */
  const fire = () => {
    const [timer] = armed();
    if (timer === undefined) throw new Error("no timer armed");
    clock.pass(clock.wall + timer.ms);
    timer.cancelled = true;
    timer.run();
  };
  return { clock, state, done, alerts, settings, session, armed, fire };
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
    clock.pass(25 * MINUTE - 1300);
    fire(); // a check that came late, as after a sleep: 300 ms are left
    expect(armed().map(({ ms }) => ms)).toEqual([300]);
    fire();
    expect(state.get()).toMatchObject({ phase: "shortBreak", endsAt: null });
    expect(armed()).toEqual([]);
  });

  it("finishes the phase at the first check past its end: a sleep across the end completes on wake", () => {
    const { clock, state, session, fire } = setup();
    session.start();
    clock.pass(90 * MINUTE);
    fire();
    expect(state.get()).toEqual({ phase: "shortBreak", cycle: 1, endsAt: null, remaining: 5 * MINUTE, length: 5 * MINUTE });
  });

  it("keeps its length when the clock moves forward past the end: the end moves with it", () => {
    const { clock, state, session, armed, fire } = setup();
    session.start();
    clock.setWall(2 * 60 * MINUTE);
    fire();
    expect(state.get()).toMatchObject({ phase: "work", endsAt: 2 * 60 * MINUTE + 25 * MINUTE });
    expect(armed().map(({ ms }) => ms)).toEqual([1000]);
    clock.pass(2 * 60 * MINUTE + 25 * MINUTE - 1000);
    fire();
    expect(state.get()).toMatchObject({ phase: "shortBreak", endsAt: null });
  });

  it("keeps its length when the clock moves back: it doesn't run long", () => {
    const { clock, state, session, fire } = setup();
    session.start();
    clock.setWall(-10 * MINUTE);
    fire();
    expect(state.get()).toMatchObject({ phase: "work", endsAt: 15 * MINUTE });
    clock.pass(15 * MINUTE - 1000);
    fire();
    expect(state.get().phase).toBe("shortBreak");
  });

  it.each([1, -1, 999, -999])("ignores a %i ms jump, rounding noise between the clocks: it writes nothing", (by) => {
    const { clock, state, session, fire } = setup();
    session.start();
    const started = state.get();
    clock.setWall(clock.wall + by);
    fire();
    expect(state.get()).toBe(started);
  });

  it("moves the end by a jump of a second", () => {
    expect(JUMP_MS).toBe(1000);
    const { clock, state, session, fire } = setup();
    session.start();
    clock.setWall(-1000);
    fire();
    expect(state.get()).toMatchObject({ endsAt: 25 * MINUTE - 1000 });
  });

  it("moves the end by the jump before an action too", () => {
    const { clock, state, session } = setup();
    session.start();
    clock.setWall(60 * MINUTE);
    session.pause();
    expect(state.get()).toEqual({ ...initial, remaining: 25 * MINUTE });
  });

  it("a clock change while paused changes nothing", () => {
    const { clock, state, session } = setup();
    session.start();
    clock.pass(MINUTE);
    session.pause();
    clock.setWall(3 * 60 * MINUTE);
    session.sync();
    expect(state.get()).toEqual({ ...initial, remaining: 24 * MINUTE });
    session.start();
    expect(state.get()).toEqual({ ...initial, remaining: 24 * MINUTE, endsAt: 3 * 60 * MINUTE + 24 * MINUTE });
  });

  it("a new session (a restart) keeps the stored end, as it can't tell a change from before it", () => {
    const { clock, state, session } = setup({ ...initial, endsAt: 10 * MINUTE });
    clock.setWall(MINUTE);
    session.sync();
    expect(state.get()).toEqual({ ...initial, endsAt: 10 * MINUTE });
  });

  it("skips and resets, stopping the checks", () => {
    const { state, session, armed } = setup();
    session.start();
    session.skip();
    expect(state.get()).toEqual({ phase: "shortBreak", cycle: 1, endsAt: null, remaining: 5 * MINUTE, length: 5 * MINUTE });
    expect(armed()).toEqual([]);
    session.start();
    session.reset();
    expect(state.get()).toEqual(initial);
    expect(armed()).toEqual([]);
  });

  it("brings the time up to date before an action: pausing past the end finishes the phase, once", () => {
    const { clock, state, session } = setup();
    session.start();
    clock.pass(30 * MINUTE);
    session.pause();
    expect(state.get()).toEqual({ phase: "shortBreak", cycle: 1, endsAt: null, remaining: 5 * MINUTE, length: 5 * MINUTE });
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
    expect(state.get()).toEqual(initial);
    expect(armed()).toEqual([]);
  });
});

describe("a phase that runs out (NOT-157)", () => {
  it("is done, and alerts once, when a check finds a running phase at its end", () => {
    const { clock, done, alerts, session, fire } = setup();
    session.start();
    clock.pass(25 * MINUTE - 2000);
    fire(); // a second before the end
    expect(alerts).toEqual([]);
    expect(done.get()).toBe(false);
    fire();
    expect(alerts).toEqual([25 * MINUTE]);
    expect(done.get()).toBe(true);
    session.sync();
    expect(alerts).toHaveLength(1);
    expect(done.get()).toBe(true);
  });

  it("is done before the timer moves on, so whoever reads both never sees the next phase without it", () => {
    const { clock, state, done, session, fire } = setup();
    const seen: unknown[] = [];
    state.subscribe((timer) => seen.push([timer.phase, done.get()]));
    session.start();
    clock.pass(25 * MINUTE);
    fire();
    expect(seen).toEqual([
      ["work", false],
      ["shortBreak", true],
    ]);
  });

  it("alerts on load for a stored session whose end passed while unloaded", () => {
    const { done, alerts, session } = setup({ ...initial, endsAt: -1 });
    session.sync();
    expect(alerts).toEqual([0]);
    expect(done.get()).toBe(true);
  });

  it.each([
    ["skip", (s: ReturnType<typeof setup>["session"]) => s.skip()],
    ["reset", (s: ReturnType<typeof setup>["session"]) => s.reset()],
    ["pause", (s: ReturnType<typeof setup>["session"]) => s.pause()],
  ])("doesn't alert on %s, even past the end: the user acted", (_, act) => {
    const { clock, done, alerts, session } = setup();
    session.start();
    clock.pass(30 * MINUTE);
    act(session);
    expect(alerts).toEqual([]);
    expect(done.get()).toBe(false);
  });

  it("doesn't alert for a stopped timer, a running one before its end, or a stored value that isn't a timer", () => {
    for (const stored of [initial, { ...initial, endsAt: 10 * MINUTE }, { phase: "nap", endsAt: -1 }]) {
      const { alerts, session } = setup(stored);
      session.sync();
      expect(alerts).toEqual([]);
    }
  });

  it.each([
    ["start", (s: ReturnType<typeof setup>["session"]) => s.start(), "running"],
    ["skip", (s: ReturnType<typeof setup>["session"]) => s.skip(), "stopped"],
    ["reset", (s: ReturnType<typeof setup>["session"]) => s.reset(), "stopped"],
    ["dismiss", (s: ReturnType<typeof setup>["session"]) => s.dismiss(), "stopped"],
  ])("stays done until the user acts: %s ends it", (_, act, after) => {
    const { clock, done, state, session, fire } = setup();
    session.start();
    clock.pass(25 * MINUTE);
    fire();
    session.sync();
    expect(done.get()).toBe(true);
    act(session);
    expect(done.get()).toBe(false);
    expect(state.get().endsAt === null ? "stopped" : "running").toBe(after);
  });

  it("dismiss keeps the timer as it is", () => {
    const { state, session } = setup({ phase: "shortBreak", cycle: 1, endsAt: null, remaining: 5 * MINUTE, length: 5 * MINUTE });
    const before = state.get();
    session.dismiss();
    expect(state.get()).toBe(before);
  });

  it("reads a stored done that isn't true as not done", () => {
    const { done, session } = setup();
    done.set("yes");
    session.sync();
    expect(done.get()).toBe(false);
  });
});

describe("the lengths in a session (NOT-158)", () => {
  const OTHER: Lengths = { work: 40 * MINUTE, shortBreak: 10 * MINUTE, longBreak: 30 * MINUTE };

  it("an idle phase takes a new length at the next sync", () => {
    const { state, settings, session } = setup();
    settings.lengths = OTHER;
    session.sync();
    expect(state.get()).toEqual({ ...initial, remaining: 40 * MINUTE, length: 40 * MINUTE });
    session.start();
    expect(state.get().endsAt).toBe(40 * MINUTE);
  });

  it("a running phase keeps its end; the phase after it takes the new length", () => {
    const { clock, state, settings, session, fire } = setup();
    session.start();
    settings.lengths = OTHER;
    session.sync();
    expect(state.get()).toEqual({ ...initial, endsAt: 25 * MINUTE });
    clock.pass(25 * MINUTE - 1000);
    fire();
    expect(state.get()).toEqual({ phase: "shortBreak", cycle: 1, endsAt: null, remaining: 10 * MINUTE, length: 10 * MINUTE });
  });

  it("a paused phase keeps its time left and its length", () => {
    const { clock, state, settings, session } = setup();
    session.start();
    clock.pass(10 * MINUTE);
    session.pause();
    settings.lengths = { ...OTHER, work: 5 * MINUTE };
    session.sync();
    expect(state.get()).toEqual({ ...initial, remaining: 15 * MINUTE });
    session.skip();
    expect(state.get()).toMatchObject({ phase: "shortBreak", length: 10 * MINUTE });
    session.reset();
    expect(state.get()).toMatchObject({ phase: "work", cycle: 0, length: 5 * MINUTE });
  });

  it("a stored value that isn't a timer starts over at the lengths set", () => {
    const { state, settings, session } = setup({ phase: "nap" });
    settings.lengths = OTHER;
    session.sync();
    expect(state.get()).toMatchObject({ phase: "work", remaining: 40 * MINUTE, length: 40 * MINUTE });
  });
});
