# Baseline timings

Measured by `pnpm baseline` (`scripts/baseline.ts`) on 2026-12-16. Each item ran 3 times, one after another. Nothing else from this repo ran at the same time. A cold `pnpm install` is not included.

Host: Apple M2 Pro, 10 cores, 16 GB RAM, macOS 27.2.0 (Darwin), Node v26.14.0.

| Item | Command | Min (s) | Max (s) | Runs (s) |
| --- | --- | ---: | ---: | --- |
| Dev server start, cold (`.next` removed): stack up and first `/login` 200 | `pnpm dev` | 2.75 | 2.97 | 2.97, 2.78, 2.75 |
| Dev server start, warm (dev cache kept): stack up and first `/login` 200 | `pnpm dev` | 2.73 | 2.73 | 2.73, 2.73, 2.73 |
| Production build, cold (`.next` removed) | `rm -rf .next && pnpm build` | 4.88 | 4.99 | 4.99, 4.88, 4.90 |
| Production build after a one-line change | `edit one line, then pnpm build` | 2.65 | 2.89 | 2.89, 2.69, 2.65 |
| Lint | `pnpm lint` | 1.85 | 2.46 | 2.46, 1.88, 1.85 |
| Typecheck | `pnpm typecheck` | 1.46 | 1.47 | 1.46, 1.47, 1.46 |
| Unit tests | `pnpm test:unit` | 0.55 | 0.61 | 0.61, 0.55, 0.55 |
| Property tests | `pnpm test:prop` | 0.65 | 0.66 | 0.66, 0.65, 0.65 |
| Integration tests (starts its own Postgres) | `pnpm test:int` | 8.81 | 8.89 | 8.89, 8.82, 8.81 |
| Check command | `pnpm check` | 12.82 | 12.92 | 12.82, 12.92, 12.89 |
| E2E suite (stack start, 28 tests incl. 12 screenshots) | `pnpm e2e:run` | 17.10 | 18.59 | 17.10, 18.10, 18.59 |
| 12 screenshots, whole command (stack start, sign-in, 12 tests) | `pnpm e2e:run --project screenshots` | 8.14 | 9.17 | 9.17, 8.14, 8.82 |
| 12 screenshots, the 12 tests only (sum of test durations) | `same run, from the JSON reporter` | 3.03 | 3.05 | 3.05, 3.04, 3.03 |

Notes:

- Dev server start, cold (`.next` removed): stack up and first `/login` 200: Starts Postgres, fakepay, the mail catcher, the worker and `next dev`; the time includes the first compile of `/login`.
- Production build after a one-line change: Each run changes the same line in `src/components/app/page-header.tsx` after a previous build.
- E2E suite (stack start, 28 tests incl. 12 screenshots): Needs a production build; build time is in the rows above.
- Wall-clock time with `performance.now()` around each child process.
- E2E and screenshot rows include starting embedded Postgres, migrating, seeding, and starting fakepay, the mail catcher, the worker and `next start`.
