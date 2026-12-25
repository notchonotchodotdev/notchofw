import type { Store } from "@notcho/sdk";
import { type Lengths, pause, reset, restore, retime, shift, skip, start, type Timer, tick } from "./timer.ts";

/**
 * How often a running session reads the clocks. Its end is a wall-clock time, as the countdown shows and storage
 * keeps across restarts; when the user or NTP moves the clock, the next check moves the end by the same jump, so the
 * session keeps its length and the countdown its time left.
 */
export const CHECK_MS = 1000;

/** A smaller gap between the clocks is the rounding of two clocks read apart, not a clock change: the end stays. */
export const JUMP_MS = 1000;

/** The wall clock, the monotonic clock (counting sleep) and a timer on it: in the sandbox, `Date.now`, `performance.now`
 * and `setTimeout`. */
export interface Clock {
  now(): number;
  monotonic(): number;
  /** Runs `run` after `ms`; returns a function that cancels it. */
  after(ms: number, run: () => void): () => void;
}

/** What a phase that runs out on its own sets off (NOT-157). */
export interface Ending {
  /** Whether the last phase ran out and the user hasn't acted since; a stored value other than `true` reads as not. */
  readonly done: Store<boolean>;
  /** Asks the user to start the next phase (`notch.expand`, §9.4). */
  alert(): void;
}

type Action = (timer: Timer, now: number, lengths: Lengths) => Timer;

/**
 * The Focus actions over a store holding the timer, kept up to date by one timer while the session runs. `lengths`
 * gives the lengths set now; a phase not started takes them at the next action or `sync`.
 */
export function focusSession(state: Store<Timer>, lengths: () => Lengths, clock: Clock, ending: Ending) {
  let cancel = () => {};
  // The clocks at the last update: how far the wall clock moved beyond the time that passed is a clock change. A new
  // session (a restart) has none, so it keeps the stored end.
  let last: { wall: number; mono: number } | undefined;
  const update = (action: Action, byUser: boolean) => () => {
    const now = clock.now();
    const mono = clock.monotonic();
    const gap = last === undefined ? 0 : now - last.wall - (mono - last.mono);
    const jump = Math.abs(gap) < JUMP_MS ? 0 : gap;
    last = { wall: now, mono };
    const set = lengths();
    // Up to date first, so an action after a missed end (a sleep) acts on the next phase, and a stored value is checked.
    const current = shift(restore(state.get(), set), jump);
    const ticked = tick(current, now, set);
    const next = action(retime(ticked, set), now, set);
    // Only a check alerts: a user's action after a missed end already has their attention.
    const ranOut = !byUser && ticked !== current;
    const done = !byUser && (ranOut || ending.done.get() === true);
    // Done is set before the timer moves on and cleared after it, so the claim on the slots, which reads both, holds.
    if (done) ending.done.set(true);
    state.set(next);
    ending.done.set(done);
    cancel();
    cancel = next.endsAt === null ? () => {} : clock.after(Math.min(next.endsAt - now, CHECK_MS), sync);
    if (ranOut) ending.alert();
  };
  const sync = update((timer) => timer, false);
  const act = (action: Action) => update(action, true);
  return {
    start: act(start),
    pause: act(pause),
    skip: act((timer, _, set) => skip(timer, set)),
    reset: act((_, __, set) => reset(set)),
    dismiss: act((timer) => timer),
    sync,
  };
}
