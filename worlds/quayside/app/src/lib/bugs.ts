export const BUG_NAMES = [
  "double_charge",
  "tz_off_by_one",
  "retry_storm",
  "trial_one_day_late",
  "webhook_unsigned",
  "stale_relative_time",
] as const;

export type BugName = (typeof BUG_NAMES)[number];

export function activeBugs(): BugName[] {
  const raw = typeof process === "undefined" ? "" : (process.env.QUAYSIDE_BUGS ?? "");
  return raw
    .split(",")
    .map((s) => s.trim())
    .filter((s): s is BugName => (BUG_NAMES as readonly string[]).includes(s));
}

export function bugOn(name: BugName): boolean {
  return activeBugs().includes(name);
}
