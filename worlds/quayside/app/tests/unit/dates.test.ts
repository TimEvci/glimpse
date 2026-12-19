import { describe, expect, it } from "vitest";
import { addDays, computeDueDates, daysBetween, isOverdue, localDate, startOfLocalDay } from "@/lib/dates";

describe("time zone dates", () => {
  it("reads the calendar date in the customer's zone", () => {
    const instant = new Date("2026-03-01T20:00:00Z");
    expect(localDate(instant, "UTC")).toBe("2026-03-01");
    expect(localDate(instant, "Pacific/Auckland")).toBe("2026-03-02");
    expect(localDate(new Date("2026-03-01T03:00:00Z"), "America/Los_Angeles")).toBe("2026-02-28");
  });

  it("adds calendar days across month and leap boundaries", () => {
    expect(addDays("2028-02-28", 1)).toBe("2028-02-29");
    expect(addDays("2026-12-25", 14)).toBe("2027-01-08");
    expect(daysBetween("2026-01-31", "2026-03-01")).toBe(29);
  });

  it("finds local midnight across DST changes", () => {
    expect(startOfLocalDay("2026-03-08", "America/Los_Angeles").toISOString()).toBe("2026-03-08T08:00:00.000Z");
    expect(startOfLocalDay("2026-03-09", "America/Los_Angeles").toISOString()).toBe("2026-03-09T07:00:00.000Z");
    expect(startOfLocalDay("2026-04-05", "Pacific/Auckland").toISOString()).toBe("2026-04-04T11:00:00.000Z");
    expect(startOfLocalDay("2026-07-01", "America/St_Johns").toISOString()).toBe("2026-07-01T02:30:00.000Z");
  });

  it("puts the due date in the customer's zone, not UTC", () => {
    const due = computeDueDates(new Date("2026-03-01T20:00:00Z"), "Pacific/Auckland", 14);
    expect(due.issueDate).toBe("2026-03-02");
    expect(due.dueDate).toBe("2026-03-16");
    expect(due.dueAt.toISOString()).toBe("2026-03-16T11:00:00.000Z");
  });

  it("puts a west-of-UTC evening invoice on the local date", () => {
    const due = computeDueDates(new Date("2026-06-01T02:00:00Z"), "America/Los_Angeles", 7);
    expect(due.issueDate).toBe("2026-05-31");
    expect(due.dueDate).toBe("2026-06-07");
    expect(due.dueAt.toISOString()).toBe("2026-06-08T07:00:00.000Z");
  });

  it("is overdue from the first instant after the due day", () => {
    const dueAt = new Date("2026-03-16T11:00:00Z");
    expect(isOverdue(dueAt, new Date(dueAt.getTime() - 1))).toBe(false);
    expect(isOverdue(dueAt, dueAt)).toBe(true);
  });
});
