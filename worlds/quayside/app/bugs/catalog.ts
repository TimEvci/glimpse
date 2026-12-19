import type { BugName } from "../src/lib/bugs";

export type Catcher = { tier: "unit" | "property" | "integration" | "e2e"; file: string; test: string };

export const CATALOG: Record<BugName, { summary: string; catchers: Catcher[] }> = {
  double_charge: {
    summary: "Pay uses a fresh random idempotency key per submit, and the Pay button stays enabled while pending.",
    catchers: [
      { tier: "integration", file: "tests/integration/payments.test.ts", test: "a double submit for the same invoice creates exactly one charge" },
      { tier: "e2e", file: "e2e/payments.spec.ts", test: "a double click on Pay charges the card once" },
    ],
  },
  tz_off_by_one: {
    summary: "The issue date (and so the due date) uses the UTC calendar date instead of the customer's.",
    catchers: [
      { tier: "unit", file: "tests/unit/dates.test.ts", test: "puts the due date in the customer's zone, not UTC" },
      { tier: "property", file: "tests/property/due-dates.property.test.ts", test: "the issue date is the calendar date in the customer's zone" },
      { tier: "integration", file: "tests/integration/data.test.ts", test: "numbers invoices in sequence and computes totals and the due date in the customer's zone" },
    ],
  },
  retry_storm: {
    summary: "A failed job is requeued to run again at once, with no backoff.",
    catchers: [
      { tier: "property", file: "tests/property/backoff.property.test.ts", test: "a retry is always scheduled in the future" },
      { tier: "integration", file: "tests/integration/jobs.test.ts", test: "retries a failing job with exponential backoff and then marks it dead" },
    ],
  },
  trial_one_day_late: {
    summary: "The trial ends after 15 days instead of 14.",
    catchers: [
      { tier: "unit", file: "tests/unit/trial.test.ts", test: "expires at the end instant, not a day later" },
      { tier: "integration", file: "tests/integration/data.test.ts", test: "blocks new invoices once the trial has expired" },
    ],
  },
  webhook_unsigned: {
    summary: "The payment webhook handler skips the signature check.",
    catchers: [{ tier: "integration", file: "tests/integration/payments.test.ts", test: "rejects a webhook with a bad signature and changes nothing" }],
  },
  stale_relative_time: {
    summary: "Time labels that mount after the first page start from the first page's clock reading, so they are stale after client-side navigation.",
    catchers: [{ tier: "e2e", file: "e2e/relative-time.spec.ts", test: "'x minutes ago' labels stay fresh after client-side navigation" }],
  },
};
