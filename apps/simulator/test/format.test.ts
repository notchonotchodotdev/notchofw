import { describe, expect, it } from "vitest";
import { dateText, formatText, untilNextSecond } from "../src/render/format.ts";

const UTC = { locale: "en-US", timeZone: "UTC" };
// 2026-01-02 03:04:05.250 UTC
const NOW = Date.UTC(2026, 0, 2, 3, 4, 5, 250);

describe("formatText", () => {
  it("formats numbers in the locale", () => {
    expect(formatText({ number: { value: 1234.5 } }, UTC)).toBe("1,234.5");
    expect(formatText({ number: { value: 1234.5 } }, { locale: "de-DE" })).toBe("1.234,5");
    expect(formatText({ number: { value: 0.25, style: "percent" } }, UTC)).toBe("25%");
    expect(formatText({ number: { value: 3, style: "currency", currency: "EUR", minimumFractionDigits: 2 } }, UTC)).toBe("€3.00");
    expect(formatText({ number: { value: 1.23456, maximumFractionDigits: 1 } }, UTC)).toBe("1.2");
    expect(formatText({ number: { value: 1500, notation: "compact" } }, UTC)).toBe("1.5K");
  });

  it("formats dates, at medium when no style is given", () => {
    expect(formatText({ date: { value: NOW } }, UTC)).toBe("Jan 2, 2026");
    expect(formatText({ date: { value: NOW, timeStyle: "short" } }, UTC)).toBe("3:04 AM");
    expect(formatText({ date: { value: NOW, dateStyle: "short" } }, UTC)).toBe("1/2/26");
  });

  it("formats relative times", () => {
    expect(formatText({ relative: { value: -3, unit: "day" } }, UTC)).toBe("3 days ago");
    expect(formatText({ relative: { value: 5, unit: "minute" } }, UTC)).toBe("in 5 minutes");
  });
});

describe("dateText", () => {
  it("clock shows the current time", () => {
    expect(dateText({ style: "clock" }, NOW, UTC)).toBe("3:04 AM");
  });

  it("time shows the date's time of day", () => {
    expect(dateText({ style: "time", date: Date.UTC(2026, 0, 1, 15, 30) }, NOW, UTC)).toBe("3:30 PM");
  });

  it("timer counts up from the date", () => {
    expect(dateText({ style: "timer", date: NOW - 65_000 }, NOW, UTC)).toBe("1:05");
    expect(dateText({ style: "timer", date: NOW - 3_725_000 }, NOW, UTC)).toBe("1:02:05");
  });

  it("timer counts down to the date and stops at zero", () => {
    expect(dateText({ style: "timer", date: NOW + 9_500, countsDown: true }, NOW, UTC)).toBe("0:10");
    expect(dateText({ style: "timer", date: NOW, countsDown: true }, NOW, UTC)).toBe("0:00");
    expect(dateText({ style: "timer", date: NOW - 5_000, countsDown: true }, NOW, UTC)).toBe("0:00");
  });

  it("a timer counting up from a future date shows zero", () => {
    expect(dateText({ style: "timer", date: NOW + 5_000 }, NOW, UTC)).toBe("0:00");
  });

  it("relative picks the unit by distance", () => {
    expect(dateText({ style: "relative", date: NOW - 30_000 }, NOW, UTC)).toBe("30 seconds ago");
    expect(dateText({ style: "relative", date: NOW + 5 * 60_000 }, NOW, UTC)).toBe("in 5 minutes");
    expect(dateText({ style: "relative", date: NOW - 3 * 3_600_000 }, NOW, UTC)).toBe("3 hours ago");
    expect(dateText({ style: "relative", date: NOW - 2 * 86_400_000 }, NOW, UTC)).toBe("2 days ago");
  });

  it("relative rounds a half away from zero, as the Mac does", () => {
    expect(dateText({ style: "relative", date: NOW - 90_000 }, NOW, UTC)).toBe("2 minutes ago");
    expect(dateText({ style: "relative", date: NOW + 90_000 }, NOW, UTC)).toBe("in 2 minutes");
  });

  it("relative moves to the next unit at its boundary", () => {
    expect(dateText({ style: "relative", date: NOW - 60_000 }, NOW, UTC)).toBe("1 minute ago");
    expect(dateText({ style: "relative", date: NOW - 3_600_000 }, NOW, UTC)).toBe("1 hour ago");
    expect(dateText({ style: "relative", date: NOW - 86_400_000 }, NOW, UTC)).toBe("1 day ago");
  });

  it("styles that need a date show nothing without one", () => {
    expect(dateText({ style: "time" }, NOW, UTC)).toBe("");
    expect(dateText({ style: "timer" }, NOW, UTC)).toBe("");
    expect(dateText({ style: "relative" }, NOW, UTC)).toBe("");
  });

  it("follows a right-to-left locale's own digits and order", () => {
    expect(formatText({ number: { value: 12 } }, { locale: "ar-EG" })).toBe("١٢");
  });
});

describe("untilNextSecond", () => {
  it("waits to the next wall-clock second boundary", () => {
    expect(untilNextSecond(NOW)).toBe(750);
    expect(untilNextSecond(Date.UTC(2026, 0, 1))).toBe(1000);
  });

  it("waits to the next boundary before 1970 too, as the Mac does", () => {
    expect(untilNextSecond(-750)).toBe(750);
    expect(untilNextSecond(-1000)).toBe(1000);
  });
});
