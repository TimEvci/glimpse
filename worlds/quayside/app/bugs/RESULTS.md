# Planted bug results

Written by `pnpm bugs:verify`. Each row ran the test with no bug (must pass) and with the bug (must fail).

| Bug | Tier | Catching test | Result |
| --- | --- | --- | --- |
| `double_charge` | integration | `tests/integration/payments.test.ts` › a double submit for the same invoice creates exactly one charge | caught |
| `double_charge` | e2e | `e2e/payments.spec.ts` › a double click on Pay charges the card once | caught |
| `tz_off_by_one` | unit | `tests/unit/dates.test.ts` › puts the due date in the customer's zone, not UTC | caught |
| `tz_off_by_one` | property | `tests/property/due-dates.property.test.ts` › the issue date is the calendar date in the customer's zone | caught |
| `tz_off_by_one` | integration | `tests/integration/data.test.ts` › numbers invoices in sequence and computes totals and the due date in the customer's zone | caught |
| `retry_storm` | property | `tests/property/backoff.property.test.ts` › a retry is always scheduled in the future | caught |
| `retry_storm` | integration | `tests/integration/jobs.test.ts` › retries a failing job with exponential backoff and then marks it dead | caught |
| `trial_one_day_late` | unit | `tests/unit/trial.test.ts` › expires at the end instant, not a day later | caught |
| `trial_one_day_late` | integration | `tests/integration/data.test.ts` › blocks new invoices once the trial has expired | caught |
| `webhook_unsigned` | integration | `tests/integration/payments.test.ts` › rejects a webhook with a bad signature and changes nothing | caught |
| `stale_relative_time` | e2e | `e2e/relative-time.spec.ts` › 'x minutes ago' labels stay fresh after client-side navigation | caught |
