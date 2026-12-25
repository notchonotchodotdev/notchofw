import type { DateTextProps, TextFormat } from "../protocol.ts";

/** The system locale, and a time zone for tests (the system's when absent). */
export interface Locale {
  locale: string;
  timeZone?: string;
}

const SECOND = 1000;
const MINUTE = 60 * SECOND;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** A formatted `Text` (§10.5): formatted in the locale as it is drawn, so the plugin never sees the text. */
export function formatText(format: TextFormat, { locale, timeZone }: Locale): string {
  if ("number" in format) {
    const { value, ...options } = format.number;
    return new Intl.NumberFormat(locale, options).format(value);
  }
  if ("date" in format) {
    const { value, dateStyle, timeStyle } = format.date;
    const styles = dateStyle || timeStyle ? { dateStyle, timeStyle } : { dateStyle: "medium" as const };
    return new Intl.DateTimeFormat(locale, { ...styles, timeZone }).format(value);
  }
  return new Intl.RelativeTimeFormat(locale).format(format.relative.value, format.relative.unit);
}

/** What a `DateText` shows at `now` (§10.5). */
export function dateText(
  { style, date, countsDown }: Pick<DateTextProps, "style" | "date" | "countsDown">,
  now: number,
  locale: Locale,
): string {
  if (style === "clock") return time(now, locale);
  if (date === undefined) return "";
  switch (style) {
    case "time":
      return time(date, locale);
    case "timer":
      // A countdown rounds up, so it shows 0:00 only once it has ended.
      return countsDown ? timer(Math.ceil(Math.max(0, date - now) / SECOND)) : timer(Math.floor(Math.max(0, now - date) / SECOND));
    case "relative":
      return relative(date - now, locale);
  }
}

/** How long until the next wall-clock second starts, so ticks line up with the system clock. */
export const untilNextSecond = (now: number) => SECOND - (((now % SECOND) + SECOND) % SECOND);

const time = (at: number, { locale, timeZone }: Locale) => new Intl.DateTimeFormat(locale, { timeStyle: "short", timeZone }).format(at);

/** `M:SS`, or `H:MM:SS` from an hour. */
function timer(total: number) {
  const [h, m, s] = [Math.floor(total / 3600), Math.floor(total / 60) % 60, total % 60];
  const pad = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}

function relative(ms: number, { locale }: Locale) {
  const format = new Intl.RelativeTimeFormat(locale);
  const distance = Math.abs(ms);
  const [unit, size] =
    distance < MINUTE
      ? (["second", SECOND] as const)
      : distance < HOUR
        ? (["minute", MINUTE] as const)
        : distance < DAY
          ? (["hour", HOUR] as const)
          : (["day", DAY] as const);
  // Halves round away from zero, as Foundation does on the Mac (90 s ago is 2 minutes ago).
  return format.format(Math.sign(ms) * Math.round(Math.abs(ms) / size), unit);
}
