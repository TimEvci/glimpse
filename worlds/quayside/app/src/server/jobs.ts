import type { Prisma } from "@/generated/prisma/client";
import { backoffDelayMs, DEFAULT_BACKOFF, type BackoffOptions } from "@/lib/backoff";
import { bugOn } from "@/lib/bugs";
import type { Db } from "./db";

export type JobRow = {
  id: string;
  type: string;
  payload: unknown;
  attempts: number;
  maxAttempts: number;
  runAt: Date;
};

export type JobHandler = (payload: unknown, ctx: { db: Db; now: Date; job: JobRow }) => Promise<void>;
export type JobHandlers = Record<string, JobHandler>;

export const NIGHTLY_REMINDERS = "invoices.nightly_reminders";
export const NIGHTLY_HOUR_UTC = 2;
export const LOCK_TIMEOUT_MS = 5 * 60_000;

export async function enqueueJob(
  db: Db | Prisma.TransactionClient,
  job: { type: string; payload: Prisma.InputJsonValue; runAt: Date; uniqueKey?: string; maxAttempts?: number },
) {
  await db.job.createMany({
    data: [{ type: job.type, payload: job.payload, runAt: job.runAt, uniqueKey: job.uniqueKey ?? null, maxAttempts: job.maxAttempts ?? 5 }],
    skipDuplicates: true,
  });
}

export function nextNightlyRunAt(now: Date): Date {
  const today = Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate(), NIGHTLY_HOUR_UTC);
  return new Date(now.getTime() < today ? today : today + 86_400_000);
}

export async function ensureNightlyJob(db: Db, now: Date) {
  const runAt = nextNightlyRunAt(now);
  await enqueueJob(db, {
    type: NIGHTLY_REMINDERS,
    payload: { runAt: runAt.toISOString() },
    runAt,
    uniqueKey: `${NIGHTLY_REMINDERS}:${runAt.toISOString().slice(0, 10)}`,
    maxAttempts: 3,
  });
}

export async function claimNextJob(db: Db, now: Date): Promise<JobRow | null> {
  const staleBefore = new Date(now.getTime() - LOCK_TIMEOUT_MS);
  const rows = await db.$queryRaw<JobRow[]>`
    UPDATE "Job" SET status = 'running', "lockedAt" = ${now}, attempts = attempts + 1, "updatedAt" = ${now}
    WHERE id = (
      SELECT id FROM "Job"
      WHERE (status = 'queued' AND "runAt" <= ${now}) OR (status = 'running' AND "lockedAt" < ${staleBefore})
      ORDER BY "runAt", id
      FOR UPDATE SKIP LOCKED
      LIMIT 1
    )
    RETURNING id, type, payload, attempts, "maxAttempts", "runAt"`;
  return rows[0] ?? null;
}

export function retryAt(attempts: number, now: Date, opts: BackoffOptions = DEFAULT_BACKOFF): Date {
  if (bugOn("retry_storm")) return now;
  return new Date(now.getTime() + backoffDelayMs(attempts, opts));
}

export async function runJob(db: Db, job: JobRow, handlers: JobHandlers, now: Date, opts?: BackoffOptions) {
  const handler = handlers[job.type];
  try {
    if (!handler) throw new Error(`No handler for job type ${job.type}`);
    await handler(job.payload, { db, now, job });
    await db.job.update({ where: { id: job.id }, data: { status: "done", finishedAt: now, lockedAt: null, lastError: null } });
    return "done" as const;
  } catch (e) {
    const message = e instanceof Error ? e.message : String(e);
    const dead = job.attempts >= job.maxAttempts;
    await db.job.update({
      where: { id: job.id },
      data: dead
        ? { status: "dead", finishedAt: now, lockedAt: null, lastError: message }
        : { status: "queued", runAt: retryAt(job.attempts, now, opts), lockedAt: null, lastError: message },
    });
    return dead ? ("dead" as const) : ("retry" as const);
  }
}

export async function runDueJobs(db: Db, handlers: JobHandlers, now: Date, opts: { limit?: number; backoff?: BackoffOptions } = {}) {
  const results: { id: string; type: string; outcome: "done" | "retry" | "dead" }[] = [];
  const limit = opts.limit ?? 50;
  for (let i = 0; i < limit; i++) {
    const job = await claimNextJob(db, now);
    if (!job) break;
    results.push({ id: job.id, type: job.type, outcome: await runJob(db, job, handlers, now, opts.backoff) });
  }
  return results;
}
