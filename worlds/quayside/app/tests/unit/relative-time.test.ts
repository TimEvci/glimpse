import { describe, expect, it } from "vitest";
import { formatRelative, nextRefreshDelayMs } from "@/lib/relative-time";

const now = new Date("2026-12-01T09:00:00Z").getTime();
const ago = (ms: number) => now - ms;
const MIN = 60_000;

describe("formatRelative", () => {
  it.each([
    [0, "just now"],
    [44_000, "just now"],
    [60_000, "1 minute ago"],
    [5 * MIN, "5 minutes ago"],
    [44 * MIN, "44 minutes ago"],
    [60 * MIN, "1 hour ago"],
    [120 * MIN, "2 hours ago"],
    [30 * 60 * MIN, "1 day ago"],
    [3 * 24 * 60 * MIN, "3 days ago"],
    [60 * 24 * 60 * MIN, "2 months ago"],
    [400 * 24 * 60 * MIN, "1 year ago"],
  ])("%i ms ago is %s", (ms, text) => {
    expect(formatRelative(ago(ms), now)).toBe(text);
  });

  it("labels future times", () => {
    expect(formatRelative(now + 10 * MIN, now)).toBe("in 10 minutes");
  });

  it("refreshes recent labels often and old labels rarely", () => {
    expect(nextRefreshDelayMs(ago(MIN), now)).toBe(15_000);
    expect(nextRefreshDelayMs(ago(3 * 60 * MIN), now)).toBe(5 * MIN);
    expect(nextRefreshDelayMs(ago(3 * 24 * 60 * MIN), now)).toBe(60 * MIN);
  });
});
