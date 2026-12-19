import { createPrisma } from "@/server/db";
import { defaultHandlers } from "@/server/job-handlers";
import { ensureNightlyJob, runDueJobs } from "@/server/jobs";

const db = createPrisma();
const handlers = defaultHandlers();
const pollMs = Number(process.env.WORKER_POLL_MS ?? 500);
let stopping = false;

async function tick() {
  const now = new Date();
  await ensureNightlyJob(db, now);
  const results = await runDueJobs(db, handlers, now);
  for (const r of results) console.log(`job ${r.id} ${r.type} -> ${r.outcome}`);
}

async function loop() {
  console.log(`worker polling every ${pollMs} ms`);
  while (!stopping) {
    try {
      await tick();
    } catch (e) {
      console.error(`worker tick failed: ${e instanceof Error ? e.message : e}`);
    }
    await new Promise((r) => setTimeout(r, pollMs));
  }
  await db.$disconnect();
  process.exit(0);
}

process.on("SIGINT", () => (stopping = true));
process.on("SIGTERM", () => (stopping = true));
loop();
