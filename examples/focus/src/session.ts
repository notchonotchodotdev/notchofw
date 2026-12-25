import type { Store } from "@notcho/sdk";
import { pause, reset, restore, skip, start, type Timer, tick } from "./timer.ts";

/**
 * How often a running session reads the wall clock. Its end is a wall-clock time, as the countdown shows and storage
 * keeps across restarts, while timers run on the monotonic clock; checking every second keeps the end in step with
 * the countdown when the user or NTP moves the clock.
 */
export const CHECK_MS = 1000;

/** The wall clock, and a timer on the monotonic clock: in the sandbox, `Date.now` and `setTimeout`. */
export interface Clock {
  now(): number;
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

/** The Focus actions over a store holding the timer, kept up to date by one timer while the session runs. */
export function focusSession(state: Store<Timer>, clock: Clock, ending: Ending) {
  let cancel = () => {};
  const update = (action: (timer: Timer, now: number) => Timer, byUser: boolean) => () => {
    const now = clock.now();
    // Up to date first, so an action after a missed end (a sleep) acts on the next phase, and a stored value is checked.
    const current = restore(state.get());
    const ticked = tick(current, now);
    const next = action(ticked, now);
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
  const act = (action: (timer: Timer, now: number) => Timer) => update(action, true);
  return { start: act(start), pause: act(pause), skip: act(skip), reset: act(reset), dismiss: act((timer) => timer), sync };
}
