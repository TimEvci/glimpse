import { bugOn } from "./bugs";

export const TRIAL_DAYS = 14;
const DAY_MS = 86_400_000;

export type TrialInfo =
  | { state: "pro" }
  | { state: "active"; endsAt: Date; daysLeft: number }
  | { state: "expired"; endsAt: Date };

export function trialEndsAt(trialStartedAt: Date): Date {
  const days = bugOn("trial_one_day_late") ? TRIAL_DAYS + 1 : TRIAL_DAYS;
  return new Date(trialStartedAt.getTime() + days * DAY_MS);
}

export function trialInfo(plan: string, trialStartedAt: Date, now: Date): TrialInfo {
  if (plan === "pro") return { state: "pro" };
  const endsAt = trialEndsAt(trialStartedAt);
  const remaining = endsAt.getTime() - now.getTime();
  if (remaining <= 0) return { state: "expired", endsAt };
  return { state: "active", endsAt, daysLeft: Math.ceil(remaining / DAY_MS) };
}

export function canCreateInvoices(info: TrialInfo): boolean {
  return info.state !== "expired";
}
