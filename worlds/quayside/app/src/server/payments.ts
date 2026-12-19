import { randomUUID } from "node:crypto";
import { bugOn } from "@/lib/bugs";
import { formatMoney } from "@/lib/money";
import { verifySignature } from "@/lib/signature";
import type { Db } from "./db";
import { publishEvent, type AppEvent } from "./events";
import type { FakepayClient } from "./fakepay-client";
import { enqueueJob } from "./jobs";

export const TEST_CARDS = {
  "4242424242424242": "Visa ending 4242 (succeeds)",
  "4000000000000002": "Visa ending 0002 (declined)",
} as const;

export function paymentKey(invoiceId: string, attempt: number) {
  return `pay_${invoiceId}_${attempt}`;
}

export type PayResult = { ok: true; chargeId: string } | { ok: false; error: string };

export async function payInvoice(
  db: Db,
  fakepay: FakepayClient,
  args: { teamId: string; invoiceId: string; card: string },
): Promise<PayResult> {
  const invoice = await db.invoice.findFirst({ where: { id: args.invoiceId, teamId: args.teamId } });
  if (!invoice) return { ok: false, error: "Invoice not found" };
  if (invoice.status === "paid") return { ok: false, error: "This invoice is already paid" };
  if (!(args.card in TEST_CARDS)) return { ok: false, error: "Choose a test card" };
  const key = bugOn("double_charge") ? randomUUID() : paymentKey(invoice.id, invoice.paymentAttempt);
  const charge = await fakepay.createCharge(
    { amount: invoice.totalCents, currency: invoice.currency, reference: invoice.id, card: args.card },
    key,
  );
  await db.payment.createMany({
    data: [{ invoiceId: invoice.id, chargeId: charge.id, idempotencyKey: key, amountCents: charge.amount, status: charge.status === "failed" ? "failed" : "pending" }],
    skipDuplicates: true,
  });
  if (charge.status === "failed") {
    await db.invoice.updateMany({
      where: { id: invoice.id, paymentAttempt: invoice.paymentAttempt },
      data: { paymentAttempt: { increment: 1 } },
    });
    return { ok: false, error: `The card was declined (${charge.failure_code ?? "card_declined"}). Try another card.` };
  }
  await db.invoice.updateMany({ where: { id: invoice.id, status: "open" }, data: { status: "processing" } });
  return { ok: true, chargeId: charge.id };
}

type WebhookEvent = { id: string; type: string; data: { object: { id: string; status: string; amount: number; reference: string } } };

export type WebhookResult = { status: number; body: string };

export async function handleFakepayWebhook(
  db: Db,
  args: { rawBody: string; signature: string | null; secret: string; now: Date },
): Promise<WebhookResult> {
  if (!bugOn("webhook_unsigned") && !verifySignature(args.secret, args.signature, args.rawBody, Math.floor(args.now.getTime() / 1000)))
    return { status: 400, body: "invalid signature" };
  let event: WebhookEvent;
  try {
    event = JSON.parse(args.rawBody);
  } catch {
    return { status: 400, body: "invalid json" };
  }
  if (!event?.id || !event.data?.object?.id) return { status: 400, body: "invalid event" };
  const charge = event.data.object;
  const published: AppEvent[] = [];
  const outcome = await db.$transaction(async (tx) => {
    const seen = await tx.webhookEvent.createMany({ data: [{ id: event.id, type: event.type, receivedAt: args.now }], skipDuplicates: true });
    if (seen.count === 0) return "duplicate";
    const payment = await tx.payment.findUnique({ where: { chargeId: charge.id } });
    const invoice = await tx.invoice.findUnique({ where: { id: payment?.invoiceId ?? charge.reference }, include: { customer: true } });
    if (!invoice) return "unknown invoice";
    if (event.type === "charge.succeeded") {
      await tx.payment.upsert({
        where: { chargeId: charge.id },
        create: { invoiceId: invoice.id, chargeId: charge.id, idempotencyKey: "webhook", amountCents: charge.amount, status: "succeeded", createdAt: args.now },
        update: { status: "succeeded" },
      });
      const updated = await tx.invoice.updateMany({ where: { id: invoice.id, status: { not: "paid" } }, data: { status: "paid", paidAt: args.now } });
      if (updated.count === 1) {
        await tx.activity.create({
          data: { teamId: invoice.teamId, kind: "invoice.paid", message: `Invoice ${invoice.number} paid by ${invoice.customer.name}`, invoiceId: invoice.id, createdAt: args.now },
        });
        await enqueueJob(tx, {
          type: "email.send",
          payload: {
            to: invoice.customer.email,
            subject: `Receipt for ${invoice.number}`,
            text: `Thank you. We received ${formatMoney(invoice.totalCents, invoice.currency)} for invoice ${invoice.number}.`,
          },
          runAt: args.now,
          uniqueKey: `receipt:${invoice.id}`,
        });
        published.push({ type: "invoice.paid", teamId: invoice.teamId, invoiceId: invoice.id, number: invoice.number, at: args.now.toISOString() });
      }
    } else if (event.type === "charge.failed") {
      await tx.payment.updateMany({ where: { chargeId: charge.id }, data: { status: "failed" } });
    }
    return "ok";
  });
  for (const e of published) await publishEvent(db, e);
  return { status: 200, body: outcome };
}
