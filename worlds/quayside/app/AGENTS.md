# Quayside

Quayside is a fictional invoicing app for small teams. It is the standard test target for Glimpse. All data, names and keys are made up. It runs with no network: fonts are local and every outside service is a local fake.

## Check command

`pnpm check` runs lint, typecheck, the offline check, and the unit, property and integration tests. It must pass before any commit. It starts its own Postgres (port 54339) and needs no running services.

End-to-end tests are separate: `pnpm e2e` builds, then runs Playwright against a fresh e2e stack.

## How to run everything

| Task | Command |
| --- | --- |
| Install (once) | `XDG_CACHE_HOME=$PWD/.data/cache pnpm install && pnpm e2e:install` (the env var keeps the Prisma engine cache in the repo; browsers go to `.playwright-browsers/`) |
| Full dev stack | `pnpm dev`, then open http://127.0.0.1:3100 |
| Same stack on a production build | `pnpm build && pnpm start` |
| Seed or reset the dev database | `pnpm db:seed`, `pnpm db:reset` |
| One test tier | `pnpm test:unit`, `pnpm test:prop`, `pnpm test:int` |
| E2E (build + run) | `pnpm e2e`; without the build: `pnpm e2e:run` |
| Planted bugs | `pnpm bugs:verify` (see `bugs/README.md`) |
| Timing baseline | `pnpm baseline` writes `docs/baseline.md` |

`pnpm dev` starts five processes from `scripts/stack.ts`: embedded Postgres, fakepay, the mail catcher, the job worker and Next.js. Each profile has its own ports and data folder under `.data/`, so dev, test and e2e can run at once.

| Service | dev | e2e | Env var |
| --- | --- | --- | --- |
| App | 3100 | 3200 | `PORT`, `APP_URL` |
| Postgres | 54329 | 54349 | `PGPORT`, `DATABASE_URL` |
| Fakepay API | 4010 | 4020 | `FAKEPAY_PORT`, `FAKEPAY_API_URL` |
| Mail catcher SMTP | 1025 | 1026 | `SMTP_HOST`, `SMTP_PORT` |
| Mail catcher HTTP API | 1080 | 1081 | `MAIL_HTTP_PORT`, `MAIL_API_URL` |

Every value in `scripts/profiles.ts` can be overridden by an env var of the same name. The clock is the system clock.

Seeded logins (password `quayside-pass-1`): `admin@quayside.test` (admin), `member@quayside.test` (member), `trial@quayside.test` (admin of a trial team).

## Facts for tools

- `<html data-ready="true">` means the page has hydrated, fonts are loaded, and no `[data-skeleton]` or `[aria-busy="true"]` element is in the DOM. It turns `false` on a link click or form submit and back to `true` when the new state settles.
- `<html data-live="ready">` means the server-sent event stream is subscribed.
- The seed is fixed: ids like `inv_0010`, timestamps relative to `2026-12-01T09:00:00Z` (`prisma/seed-data.ts`). On a real clock, the seeded trial has expired and older invoices are overdue.
- Property tests use the seed in `FC_SEED` (default fixed). `FC_SEED=random` explores.
- Fakepay test cards: `4242424242424242` succeeds, `4000000000000002` is declined. Its HTTP API lists charges at `GET /v1/charges?reference=<invoiceId>`.
- The mail catcher lists messages at `GET /api/messages?to=<address>`.

## Glimpse cases

`cases/*.json` hold the 28 e2e tests as Glimpse cases, one per Playwright test, run in the Glimpse VM from the repo root: `sh worlds/quayside/build.sh && python3 tools/cases.py worlds/quayside/app/cases`. The Playwright specs stay as the reference; a change to one needs the same change to its case. `pnpm-workspace.yaml` installs the Linux musl arm64 builds of native packages for the VM.

## Critical paths

Deploys: nothing

- Payments: `src/server/payments.ts`, `services/fakepay/`. One idempotency key per invoice payment attempt; the webhook is verified by HMAC over the raw body.
- Auth and roles: `src/server/auth.ts`, `src/server/session.ts`.
- Job queue: `src/server/jobs.ts`, `src/worker/main.ts`.

<!-- BEGIN:nextjs-agent-rules -->

## This is NOT the Next.js you know

This version has breaking changes — APIs, conventions, and file structure may all differ from your training data. Read the relevant guide in `node_modules/next/dist/docs/` (resolved from this file's directory; in monorepos the `next` package may not be visible from the repo root) before writing any code. Heed deprecation notices.

This block is written and re-added by `next dev` — verify at `node_modules/next/dist/server/lib/generate-agent-files.js`. Removing it from a diff only re-creates the uncommitted change; committing it with your work keeps the tree clean.

<!-- END:nextjs-agent-rules -->

<!-- BEGIN:nextjs-agent-upgrade -->

## Next.js upgrade reminders

Upgrade reminders emitted by this project's installed Next.js CLI during `next dev` or `next build` are part of the `experimental.agentUpgrade` workflow. Follow these reminders' instructions while respecting user instructions declining upgrades.

<!-- END:nextjs-agent-upgrade -->
