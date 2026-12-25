// What the views show, as pure functions of the timer and the wall-clock time, so they are unit and mutation tested.
import { DURATIONS, LONG_BREAK_EVERY, type Timer } from "./timer.ts";

/** The ms left in the phase at `now`: counted to the end while running, never below 0. */
export function left(timer: Timer, now: number): number {
  return timer.endsAt === null ? timer.remaining : Math.max(0, timer.endsAt - now);
}

/** The fraction of the phase left, held within 0–1 (a clock moved back can put the end further away than a phase). */
export function fractionLeft(timer: Timer, now: number): number {
  return Math.min(1, left(timer, now) / DURATIONS[timer.phase]);
}

const pad = (n: number) => String(n).padStart(2, "0");

/** `mm:ss`, rounded up, so a phase reads 25:00 as it starts and 00:01 in its last second. */
export function countdown(ms: number): string {
  const seconds = Math.ceil(ms / 1000);
  return `${pad(Math.floor(seconds / 60))}:${pad(seconds % 60)}`;
}

/** The title once a phase has run out, from the phase waiting after it: a work session's with its count, else a break's. */
export function doneTitle(timer: Timer): string {
  return timer.phase === "work" ? "Break done" : `Focus done · ${timer.cycle} of ${LONG_BREAK_EVERY}`;
}
