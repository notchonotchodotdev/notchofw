// The lengths the user sets, as pure functions, so they are unit and mutation tested.
import { DEFAULT_LENGTHS, type Lengths, type Phase } from "./timer.ts";

const MINUTE = 60_000;

/** Each length's range, in whole minutes: the settings' sliders. */
export const LIMITS: Readonly<Record<Phase, { min: number; max: number }>> = {
  work: { min: 5, max: 60 },
  shortBreak: { min: 1, max: 30 },
  longBreak: { min: 5, max: 45 },
};

const valid = (phase: Phase, ms: unknown) =>
  Number.isInteger(ms) &&
  (ms as number) % MINUTE === 0 &&
  (ms as number) >= LIMITS[phase].min * MINUTE &&
  (ms as number) <= LIMITS[phase].max * MINUTE;

/** Stored lengths, each checked on its own: one this version couldn't have set takes its default. */
export function restoreLengths(value: unknown): Lengths {
  const stored = (typeof value === "object" && value !== null ? value : {}) as Record<Phase, unknown>;
  const phases = Object.keys(DEFAULT_LENGTHS) as Phase[];
  if (phases.every((phase) => valid(phase, stored[phase]))) return value as Lengths;
  return Object.fromEntries(
    phases.map((phase) => [phase, valid(phase, stored[phase]) ? stored[phase] : DEFAULT_LENGTHS[phase]]),
  ) as Lengths;
}

/** `lengths` with one set from a slider's minutes, rounded to a whole minute and held to its range. */
export function withLength(lengths: Lengths, phase: Phase, minutes: number): Lengths {
  const { min, max } = LIMITS[phase];
  return { ...lengths, [phase]: Math.min(max, Math.max(min, Math.round(minutes))) * MINUTE };
}
