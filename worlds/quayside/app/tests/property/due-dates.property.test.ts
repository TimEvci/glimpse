import fc from "fast-check";
import { describe, expect, it } from "vitest";
import { addDays, computeDueDates, daysBetween, localDate } from "@/lib/dates";

const ZONES = [
  "UTC",
  "Pacific/Auckland",
  "Pacific/Kiritimati",
  "Pacific/Pago_Pago",
  "America/Los_Angeles",
  "America/St_Johns",
  "America/Santiago",
  "Europe/Berlin",
  "Asia/Kolkata",
  "Asia/Kathmandu",
  "Australia/Lord_Howe",
];

function referenceLocalDate(instant: Date, timeZone: string): string {
  const name = new Intl.DateTimeFormat("en-US", { timeZone, timeZoneName: "longOffset" })
    .formatToParts(instant)
    .find((p) => p.type === "timeZoneName")!.value;
  const m = /GMT(?:([+-])(\d{2}):(\d{2}))?/.exec(name)!;
  const offsetMin = m[1] ? (m[1] === "-" ? -1 : 1) * (Number(m[2]) * 60 + Number(m[3])) : 0;
  return new Date(instant.getTime() + offsetMin * 60_000).toISOString().slice(0, 10);
}

const instant = fc.date({ min: new Date("2000-01-01T00:00:00Z"), max: new Date("2040-01-01T00:00:00Z"), noInvalidDate: true });
const zone = fc.constantFrom(...ZONES);
const net = fc.integer({ min: 0, max: 120 });

describe("due date properties", () => {
  it("the issue date is the calendar date in the customer's zone", () => {
    fc.assert(
      fc.property(instant, zone, net, (at, tz, n) => {
        expect(computeDueDates(at, tz, n).issueDate).toBe(referenceLocalDate(at, tz));
      }),
      { numRuns: 500 },
    );
  });

  it("the due date is exactly net days after the issue date", () => {
    fc.assert(
      fc.property(instant, zone, net, (at, tz, n) => {
        const d = computeDueDates(at, tz, n);
        expect(daysBetween(d.issueDate, d.dueDate)).toBe(n);
      }),
    );
  });

  it("the invoice turns overdue at the first instant after the local due day", () => {
    fc.assert(
      fc.property(instant, zone, net, (at, tz, n) => {
        const d = computeDueDates(at, tz, n);
        expect(localDate(d.dueAt, tz)).toBe(addDays(d.dueDate, 1));
        expect(localDate(new Date(d.dueAt.getTime() - 1), tz)).toBe(d.dueDate);
        expect(d.dueAt.getTime()).toBeGreaterThan(at.getTime());
      }),
      { numRuns: 500 },
    );
  });
});
