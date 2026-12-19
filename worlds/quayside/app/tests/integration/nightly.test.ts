import { afterAll, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { SEED_EPOCH } from "../../prisma/seed-data";
import { prisma } from "@/server/db";
import { defaultHandlers } from "@/server/job-handlers";
import { ensureNightlyJob, NIGHTLY_REMINDERS, runDueJobs } from "@/server/jobs";
import { resetDb, startMailcatcher } from "../helpers/world";

let mail: Awaited<ReturnType<typeof startMailcatcher>>;
beforeAll(async () => {
  mail = await startMailcatcher();
});
afterAll(async () => {
  await mail.close();
});
beforeEach(async () => {
  await resetDb();
  mail.messages.length = 0;
});

describe("nightly overdue reminders", () => {
  it("schedules one nightly job at 02:00 UTC, however often the worker asks", async () => {
    await ensureNightlyJob(prisma, SEED_EPOCH);
    await ensureNightlyJob(prisma, new Date(SEED_EPOCH.getTime() + 60_000));
    const jobs = await prisma.job.findMany({ where: { type: NIGHTLY_REMINDERS } });
    expect(jobs.map((j) => [j.uniqueKey, j.runAt.toISOString()])).toEqual([[`${NIGHTLY_REMINDERS}:2026-12-02`, "2026-12-02T02:00:00.000Z"]]);
  });

  it("emails each overdue customer once per run and not again within a week", async () => {
    const handlers = defaultHandlers({ host: "127.0.0.1", port: mail.smtpPort });
    await ensureNightlyJob(prisma, SEED_EPOCH);
    const night = new Date("2026-12-02T02:00:00.000Z");
    await runDueJobs(prisma, handlers, night);
    await runDueJobs(prisma, handlers, night);
    const overdue = await prisma.invoice.findMany({ where: { status: { in: ["open", "processing"] }, dueAt: { lte: night } }, orderBy: { number: "asc" } });
    expect(overdue.map((i) => i.number)).toEqual(["INV-0003", "INV-0005", "INV-0007"]);
    expect(mail.messages.map((m) => m.subject).sort()).toEqual(overdue.map((i) => `Reminder: ${i.number} is overdue`));
    expect(mail.messages.find((m) => m.subject.includes("INV-0003"))?.to).toEqual(["accounts@lanternfish.test"]);

    await ensureNightlyJob(prisma, night);
    const nextNight = new Date("2026-12-03T02:00:00.000Z");
    await runDueJobs(prisma, handlers, nextNight);
    expect(mail.messages).toHaveLength(3);
    expect((await prisma.job.findFirstOrThrow({ where: { uniqueKey: `${NIGHTLY_REMINDERS}:2026-12-03` } })).status).toBe("done");
  });
});
