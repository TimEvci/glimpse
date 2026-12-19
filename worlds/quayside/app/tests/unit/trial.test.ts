import { describe, expect, it } from "vitest";
import { canCreateInvoices, TRIAL_DAYS, trialEndsAt, trialInfo } from "@/lib/trial";

const start = new Date("2026-12-01T09:00:00Z");
const DAY = 86_400_000;

describe("trial", () => {
  it("lasts exactly 14 days", () => {
    expect(TRIAL_DAYS).toBe(14);
    expect(trialEndsAt(start).toISOString()).toBe("2026-12-15T09:00:00.000Z");
  });

  it("is active one millisecond before the end", () => {
    const info = trialInfo("trial", start, new Date(start.getTime() + 14 * DAY - 1));
    expect(info).toMatchObject({ state: "active", daysLeft: 1 });
  });

  it("expires at the end instant, not a day later", () => {
    expect(trialInfo("trial", start, new Date(start.getTime() + 14 * DAY)).state).toBe("expired");
    expect(trialInfo("trial", start, new Date(start.getTime() + 14 * DAY + 3_600_000)).state).toBe("expired");
  });

  it("counts days left", () => {
    expect(trialInfo("trial", start, start)).toMatchObject({ state: "active", daysLeft: 14 });
    expect(trialInfo("trial", start, new Date(start.getTime() + 3 * DAY))).toMatchObject({ daysLeft: 11 });
  });

  it("does not apply to pro teams and blocks invoices only when expired", () => {
    expect(trialInfo("pro", start, new Date(start.getTime() + 100 * DAY))).toEqual({ state: "pro" });
    expect(canCreateInvoices({ state: "pro" })).toBe(true);
    expect(canCreateInvoices(trialInfo("trial", start, new Date(start.getTime() + 15 * DAY)))).toBe(false);
  });
});
