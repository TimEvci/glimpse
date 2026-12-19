import { formatIsoDate, dateFromDb } from "@/lib/dates";
import { formatMoney } from "@/lib/money";
import type { Db } from "./db";
import { enqueueJob } from "./jobs";

export const REMINDER_INTERVAL_MS = 7 * 86_400_000;

export async function sendOverdueReminders(db: Db, now: Date) {
  const due = await db.invoice.findMany({
    where: {
      status: { in: ["open", "processing"] },
      dueAt: { lte: now },
      OR: [{ lastReminderAt: null }, { lastReminderAt: { lte: new Date(now.getTime() - REMINDER_INTERVAL_MS) } }],
    },
    include: { customer: true },
    orderBy: { number: "asc" },
  });
  for (const inv of due) {
    await db.$transaction(async (tx) => {
      await enqueueJob(tx, {
        type: "email.send",
        payload: {
          to: inv.customer.email,
          subject: `Reminder: ${inv.number} is overdue`,
          text: `Invoice ${inv.number} for ${formatMoney(inv.totalCents, inv.currency)} was due on ${formatIsoDate(dateFromDb(inv.dueDate))}.`,
        },
        runAt: now,
        uniqueKey: `reminder:${inv.id}:${now.toISOString().slice(0, 10)}`,
      });
      await tx.invoice.update({ where: { id: inv.id }, data: { lastReminderAt: now } });
    });
  }
  return due.map((i) => i.id);
}
