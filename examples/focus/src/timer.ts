// The Focus timer as pure functions of the state and the wall-clock time: no timers, no globals, so the model is
// unit tested and mutation tested on its own. Time is kept as an end timestamp, never as a count of ticks.

const MINUTE = 60_000;

export type Phase = "work" | "shortBreak" | "longBreak";

/** How long each phase lasts, in ms: what the user set (`settings.ts`), these by default. */
export type Lengths = Readonly<Record<Phase, number>>;

export const DEFAULT_LENGTHS: Lengths = { work: 25 * MINUTE, shortBreak: 5 * MINUTE, longBreak: 15 * MINUTE };

/** Every this many work sessions, the break is a long one. */
export const LONG_BREAK_EVERY = 4;

/** The timer: running while `endsAt` is set, else stopped with `remaining` left. Plain JSON, so it can be stored. */
export interface Timer {
  readonly phase: Phase;
  /** Work sessions finished since the last long break. */
  readonly cycle: number;
  /** While running: the wall-clock time (epoch ms) the phase ends. */
  readonly endsAt: number | null;
  /** While stopped: the ms left in the phase, its whole length until it starts. */
  readonly remaining: number;
  /** The phase's length, in ms, kept from when it was made: a new length waits for the next phase. */
  readonly length: number;
}

const stopped = (phase: Phase, cycle: number, lengths: Lengths): Timer => ({
  phase,
  cycle,
  endsAt: null,
  remaining: lengths[phase],
  length: lengths[phase],
});

/** The first work session at the default lengths, not started. */
export const initial: Timer = stopped("work", 0, DEFAULT_LENGTHS);

/** Stopped with time already used is paused; stopped at the phase's whole length is idle. */
export function status(timer: Timer): "idle" | "running" | "paused" {
  if (timer.endsAt !== null) return "running";
  return timer.remaining < timer.length ? "paused" : "idle";
}

/** Starts or resumes the phase: it ends the time left from `now`. */
export function start(timer: Timer, now: number): Timer {
  return timer.endsAt === null ? { ...timer, endsAt: now + timer.remaining } : timer;
}

/** Stops the phase, keeping the time left to the millisecond; at or past its end, finishes it instead. */
export function pause(timer: Timer, now: number, lengths: Lengths): Timer {
  if (timer.endsAt === null) return timer;
  const remaining = timer.endsAt - now;
  return remaining > 0 ? { ...timer, endsAt: null, remaining } : skip(timer, lengths);
}

/** Finishes a running phase whose end has come, however late (after a sleep, say); otherwise changes nothing. */
export function tick(timer: Timer, now: number, lengths: Lengths): Timer {
  return timer.endsAt !== null && now >= timer.endsAt ? skip(timer, lengths) : timer;
}

/** A running phase's end moved `by` ms, as the wall clock jumped: a clock change doesn't change how long it runs. */
export function shift(timer: Timer, by: number): Timer {
  return timer.endsAt === null || by === 0 ? timer : { ...timer, endsAt: timer.endsAt + by };
}

/** Ends the phase now, as if it had run out: work counts as a cycle. The next phase waits to be started. */
export function skip(timer: Timer, lengths: Lengths): Timer {
  if (timer.phase === "work") {
    const cycle = timer.cycle + 1;
    return stopped(cycle % LONG_BREAK_EVERY === 0 ? "longBreak" : "shortBreak", cycle, lengths);
  }
  return timer.phase === "longBreak" ? reset(lengths) : stopped("work", timer.cycle, lengths);
}

/** Back to the first work session, not started. */
export function reset(lengths: Lengths): Timer {
  return stopped("work", 0, lengths);
}

/** A phase not started takes the lengths now set; one running or paused keeps its own until it ends. */
export function retime(timer: Timer, lengths: Lengths): Timer {
  return status(timer) === "idle" && timer.length !== lengths[timer.phase] ? stopped(timer.phase, timer.cycle, lengths) : timer;
}

/** A stored timer, or a reset one when it isn't a timer this model could have made (another version's, say). */
export function restore(value: unknown, lengths: Lengths): Timer {
  if (typeof value !== "object" || value === null) return reset(lengths);
  const { phase, cycle, endsAt, remaining, length } = value as Record<string, unknown>;
  // Number.isFinite and Object.hasOwn are false for every other type, so they check the types too.
  const valid =
    Object.hasOwn(DEFAULT_LENGTHS, phase as PropertyKey) &&
    Number.isInteger(cycle) &&
    (cycle as number) >= 0 &&
    (cycle as number) <= LONG_BREAK_EVERY &&
    (endsAt === null || Number.isFinite(endsAt)) &&
    Number.isFinite(remaining) &&
    Number.isFinite(length) &&
    (remaining as number) > 0 &&
    (remaining as number) <= (length as number);
  return valid ? (value as Timer) : reset(lengths);
}
