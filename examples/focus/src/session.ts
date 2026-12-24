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

/** The Focus actions over a store holding the timer, kept up to date by one timer while the session runs. */
export function focusSession(state: Store<Timer>, clock: Clock) {
  let cancel = () => {};
  const update = (action: (timer: Timer, now: number) => Timer) => () => {
    const now = clock.now();
    // Up to date first, so an action after a missed end (a sleep) acts on the next phase, and a stored value is checked.
    const next = action(tick(restore(state.get()), now), now);
    state.set(next);
    cancel();
    cancel = next.endsAt === null ? () => {} : clock.after(Math.min(next.endsAt - now, CHECK_MS), sync);
  };
  const sync = update((timer) => timer);
  return { start: update(start), pause: update(pause), skip: update(skip), reset: update(reset), sync };
}
