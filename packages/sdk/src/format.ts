import type { RelativeUnit, TextFormat } from "./protocol.ts";

/** The generated options of one kind of format, without its value. */
type Options<K extends string> = Omit<Extract<TextFormat, Record<K, unknown>>[K], "value">;

/** `Intl.NumberFormat`-style options; `currency` (an ISO 4217 code) goes with the `currency` style. */
export type NumberOptions = Options<"number">;
/** The date, the time or both; the date at `medium` length when neither is given. */
export type DateOptions = Options<"date">;

function finite(helper: string, value: number) {
  if (!Number.isFinite(value)) throw new RangeError(`format.${helper} needs a finite number; got ${value}.`);
  return value;
}

/**
 * Values for `<Text format={…} />` that the host formats in the system locale when it draws them (§10.5).
 * The sandbox has no `Intl`, so a plugin never sees the formatted text.
 */
export const format = {
  /** A number, e.g. `format.number(0.25, { style: "percent" })`. */
  number(value: number, options: NumberOptions = {}): TextFormat {
    return { number: { value: finite("number", value), ...options } };
  },
  /** A date from a `Date` or epoch milliseconds (fractions are dropped). */
  date(date: Date | number, options: DateOptions = {}): TextFormat {
    // A Date beyond ±8.64e15 ms is invalid too: its time is NaN, which matches the core's check.
    const value = new Date(date).getTime();
    if (Number.isNaN(value)) throw new RangeError("format.date got an invalid date.");
    return { date: { value, ...options } };
  },
  /** `value` units from now, e.g. `format.relative(-3, "day")` is "3 days ago". It doesn't update; `DateText` does. */
  relative(value: number, unit: RelativeUnit): TextFormat {
    // The core refuses more, so a host can count the units in an integer.
    if (Math.abs(finite("relative", value)) > 1e12) {
      throw new RangeError(`format.relative needs at most 1e12 units either way; got ${value}.`);
    }
    return { relative: { value, unit } };
  },
};
