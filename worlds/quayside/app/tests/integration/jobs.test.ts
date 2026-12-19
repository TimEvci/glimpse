import { afterAll, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { prisma } from "@/server/db";
import { defaultHandlers } from "@/server/job-handlers";
import { claimNextJob, enqueueJob, runDueJobs, type JobHandlers } from "@/server/jobs";
import { resetDb, startMailcatcher } from "../helpers/world";

const t0 = new Date("2026-12-01T10:00:00.000Z");
const at = (ms: number) => new Date(t0.getTime() + ms);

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

const failing: JobHandlers = {
  flaky: async () => {
    throw new Error("downstream is down");
  },
};

describe("job queue", () => {
  it("retries a failing job with exponential backoff and then marks it dead", async () => {
    await enqueueJob(prisma, { type: "flaky", payload: {}, runAt: t0, maxAttempts: 4 });
    const runs: string[] = [];
    let clock = t0.getTime();
    for (let step = 0; step < 200 && runs.length < 10; step++) {
      const results = await runDueJobs(prisma, failing, new Date(clock));
      for (const r of results) runs.push(`${new Date(clock).toISOString()} ${r.outcome}`);
      clock += 250;
    }
    expect(runs).toEqual([
      "2026-12-01T10:00:00.000Z retry",
      "2026-12-01T10:00:01.000Z retry",
      "2026-12-01T10:00:03.000Z retry",
      "2026-12-01T10:00:07.000Z dead",
    ]);
    const job = await prisma.job.findFirstOrThrow({ where: { type: "flaky" } });
    expect(job).toMatchObject({ status: "dead", attempts: 4, lastError: "downstream is down" });
  });

  it("does not run a retried job again before its backoff has passed", async () => {
    await enqueueJob(prisma, { type: "flaky", payload: {}, runAt: t0 });
    expect(await runDueJobs(prisma, failing, t0)).toHaveLength(1);
    expect(await runDueJobs(prisma, failing, at(999))).toHaveLength(0);
    expect(await runDueJobs(prisma, failing, at(1000))).toHaveLength(1);
  });

  it("runs each unique job once even when enqueued twice", async () => {
    let calls = 0;
    const handlers: JobHandlers = { once: async () => void calls++ };
    await enqueueJob(prisma, { type: "once", payload: {}, runAt: t0, uniqueKey: "only-one" });
    await enqueueJob(prisma, { type: "once", payload: {}, runAt: t0, uniqueKey: "only-one" });
    await runDueJobs(prisma, handlers, t0);
    await runDueJobs(prisma, handlers, at(60_000));
    expect(calls).toBe(1);
  });

  it("reclaims a job whose worker died mid-run", async () => {
    await enqueueJob(prisma, { type: "flaky", payload: {}, runAt: t0 });
    expect(await claimNextJob(prisma, t0)).not.toBeNull();
    expect(await claimNextJob(prisma, at(60_000))).toBeNull();
    const again = await claimNextJob(prisma, at(5 * 60_000 + 1));
    expect(again?.attempts).toBe(2);
  });

  it("sends email through SMTP, and retries while the mail server is down", async () => {
    await enqueueJob(prisma, { type: "email.send", payload: { to: "ap@brackish.test", subject: "Hello", text: "Body" }, runAt: t0 });
    const down = defaultHandlers({ host: "127.0.0.1", port: 9 });
    expect((await runDueJobs(prisma, down, t0)).map((r) => r.outcome)).toEqual(["retry"]);
    expect(mail.messages).toHaveLength(0);
    const up = defaultHandlers({ host: "127.0.0.1", port: mail.smtpPort });
    expect((await runDueJobs(prisma, up, at(1000))).map((r) => r.outcome)).toEqual(["done"]);
    const res = await fetch(`${mail.apiUrl}/api/messages?to=ap@brackish.test`);
    const { data } = await res.json();
    expect(data).toHaveLength(1);
    expect(data[0]).toMatchObject({ subject: "Hello", text: "Body", from: "billing@quayside.test" });
  });
});
