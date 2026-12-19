# Planted bugs

Each bug is behind a runtime flag. Turn one on with `QUAYSIDE_BUGS=<name>` for any command: `pnpm dev`, `pnpm test`, `pnpm e2e:run`. The server reads the flag per request, so no rebuild is needed.

| Bug | What changes |
| --- | --- |
| `double_charge` | Pay uses a fresh random idempotency key per submit, and the Pay button stays enabled while pending. |
| `tz_off_by_one` | The issue date (and so the due date) uses the UTC calendar date, not the customer's. |
| `retry_storm` | A failed job is requeued to run again at once, with no backoff. |
| `trial_one_day_late` | The trial ends after 15 days instead of 14. |
| `webhook_unsigned` | The payment webhook handler skips the signature check. |
| `stale_relative_time` | "x minutes ago" labels that mount after the first page start from the first page's clock reading, so they are stale after client-side navigation. |

The catching tests are listed in `catalog.ts`. `pnpm bugs:verify` runs each one with no bug (it must pass) and with its bug (it must fail), and writes `RESULTS.md`. `pnpm bugs:verify --only tz_off_by_one` checks one bug.
