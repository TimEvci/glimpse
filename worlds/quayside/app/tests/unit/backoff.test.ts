import { describe, expect, it } from "vitest";
import { backoffDelayMs, backoffSchedule } from "@/lib/backoff";
import { nextNightlyRunAt } from "@/server/jobs";

describe("backoff", () => {
  it("doubles from one second", () => {
    expect(backoffSchedule(6)).toEqual([1000, 2000, 4000, 8000, 16000, 32000]);
  });

  it("caps at one hour", () => {
    expect(backoffDelayMs(13)).toBe(3_600_000);
    expect(backoffDelayMs(40)).toBe(3_600_000);
  });

  it("rejects attempt numbers below 1", () => {
    expect(() => backoffDelayMs(0)).toThrow();
    expect(() => backoffDelayMs(1.5)).toThrow();
  });
});

describe("nightly schedule", () => {
  it("runs at 02:00 UTC today if that is still ahead, else tomorrow", () => {
    expect(nextNightlyRunAt(new Date("2026-12-01T01:59:59Z")).toISOString()).toBe("2026-12-01T02:00:00.000Z");
    expect(nextNightlyRunAt(new Date("2026-12-01T02:00:00Z")).toISOString()).toBe("2026-12-02T02:00:00.000Z");
    expect(nextNightlyRunAt(new Date("2026-12-31T23:00:00Z")).toISOString()).toBe("2027-01-01T02:00:00.000Z");
  });
});
