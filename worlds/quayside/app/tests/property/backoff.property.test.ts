import fc from "fast-check";
import { describe, expect, it } from "vitest";
import { backoffDelayMs, backoffSchedule } from "@/lib/backoff";
import { retryAt } from "@/server/jobs";

const opts = fc.record({
  baseMs: fc.integer({ min: 1, max: 60_000 }),
  factor: fc.integer({ min: 2, max: 4 }),
  capMs: fc.integer({ min: 60_000, max: 86_400_000 }),
});

describe("backoff properties", () => {
  it("never decreases, never passes the cap, starts at the base", () => {
    fc.assert(
      fc.property(opts, fc.integer({ min: 1, max: 60 }), (o, n) => {
        const s = backoffSchedule(n, o);
        expect(s[0]).toBe(Math.min(o.baseMs, o.capMs));
        for (let i = 1; i < s.length; i++) {
          expect(s[i]).toBeGreaterThanOrEqual(s[i - 1]);
          expect(s[i]).toBeLessThanOrEqual(o.capMs);
        }
      }),
    );
  });

  it("grows by the factor until it reaches the cap", () => {
    fc.assert(
      fc.property(opts, fc.integer({ min: 1, max: 40 }), (o, attempt) => {
        const a = backoffDelayMs(attempt, o);
        const b = backoffDelayMs(attempt + 1, o);
        expect(b).toBe(Math.min(o.capMs, a * o.factor));
      }),
    );
  });

  it("a retry is always scheduled in the future", () => {
    fc.assert(
      fc.property(fc.integer({ min: 1, max: 50 }), fc.date({ min: new Date("2000-01-01"), max: new Date("2100-01-01"), noInvalidDate: true }), (attempt, now) => {
        expect(retryAt(attempt, now).getTime()).toBeGreaterThan(now.getTime());
      }),
    );
  });
});
