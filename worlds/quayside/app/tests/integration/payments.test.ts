import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { signPayload } from "@/lib/signature";
import { prisma } from "@/server/db";
import { closeEventHub, subscribe, type AppEvent } from "@/server/events";
import { fakepayClient } from "@/server/fakepay-client";
import { handleFakepayWebhook, payInvoice } from "@/server/payments";
import { API_KEY, resetDb, startPaymentWorld, waitFor, WEBHOOK_SECRET } from "../helpers/world";

const OK_CARD = "4242424242424242";
const DECLINE_CARD = "4000000000000002";

let world: Awaited<ReturnType<typeof startPaymentWorld>>;
let client: ReturnType<typeof fakepayClient>;

beforeAll(async () => {
  world = await startPaymentWorld({ webhookDelayMs: 300 });
  client = fakepayClient(world.fakepay.url, API_KEY);
});
afterAll(async () => {
  await world.close();
  await closeEventHub();
});
beforeEach(async () => {
  await world.fakepay.drain();
  await resetDb();
  world.fakepay.store.reset();
  world.receiver.received.length = 0;
});
afterEach(() => {
  world.fakepay.deliveries.length = 0;
});

describe("pay invoice through fakepay", () => {
  it("charges once, then the signed webhook marks the invoice paid, queues a receipt and publishes an event", async () => {
    const events: AppEvent[] = [];
    const unsubscribe = await subscribe((e) => events.push(e));
    const result = await payInvoice(prisma, client, { teamId: "team_demo", invoiceId: "inv_0010", card: OK_CARD });
    expect(result.ok).toBe(true);
    expect((await prisma.invoice.findUniqueOrThrow({ where: { id: "inv_0010" } })).status).toBe("processing");
    const paid = await waitFor(async () => {
      const inv = await prisma.invoice.findUniqueOrThrow({ where: { id: "inv_0010" } });
      return inv.status === "paid" ? inv : null;
    });
    expect(paid.paidAt).not.toBeNull();
    expect(world.fakepay.store.list("inv_0010")).toHaveLength(1);
    const receipt = await prisma.job.findUniqueOrThrow({ where: { uniqueKey: "receipt:inv_0010" } });
    expect(receipt.type).toBe("email.send");
    expect(receipt.payload).toMatchObject({ to: "hello@saltmarsh.test", subject: "Receipt for INV-0010" });
    await waitFor(async () => events.find((e) => e.invoiceId === "inv_0010"));
    expect(events.find((e) => e.invoiceId === "inv_0010")).toMatchObject({ type: "invoice.paid", teamId: "team_demo", number: "INV-0010" });
    unsubscribe();
  });

  it("a double submit for the same invoice creates exactly one charge", async () => {
    const pay = () => payInvoice(prisma, client, { teamId: "team_demo", invoiceId: "inv_0012", card: OK_CARD });
    const concurrent = await Promise.all([pay(), pay()]);
    const sequential = await pay();
    expect([...concurrent, sequential].map((r) => r.ok && r.chargeId)).toEqual(["ch_000001", "ch_000001", "ch_000001"]);
    await waitFor(async () => (await prisma.invoice.findUniqueOrThrow({ where: { id: "inv_0012" } })).status === "paid");
    expect(world.fakepay.store.list("inv_0012")).toHaveLength(1);
    expect(await prisma.payment.count({ where: { invoiceId: "inv_0012" } })).toBe(1);
  });

  it("a declined card leaves the invoice open, and the next attempt gets a new idempotency key", async () => {
    const declined = await payInvoice(prisma, client, { teamId: "team_demo", invoiceId: "inv_0009", card: DECLINE_CARD });
    expect(declined).toMatchObject({ ok: false });
    const inv = await prisma.invoice.findUniqueOrThrow({ where: { id: "inv_0009" } });
    expect(inv.status).toBe("open");
    expect(inv.paymentAttempt).toBe(1);
    const ok = await payInvoice(prisma, client, { teamId: "team_demo", invoiceId: "inv_0009", card: OK_CARD });
    expect(ok.ok).toBe(true);
    const keys = world.fakepay.store.list("inv_0009").map((c) => c.idempotency_key);
    expect(keys).toEqual(["pay_inv_0009_0", "pay_inv_0009_1"]);
  });

  it("refuses to pay an invoice that is already paid or belongs to another team", async () => {
    expect(await payInvoice(prisma, client, { teamId: "team_demo", invoiceId: "inv_0001", card: OK_CARD })).toEqual({ ok: false, error: "This invoice is already paid" });
    expect(await payInvoice(prisma, client, { teamId: "team_trial", invoiceId: "inv_0010", card: OK_CARD })).toEqual({ ok: false, error: "Invoice not found" });
    expect(world.fakepay.store.list()).toHaveLength(0);
  });
});

describe("fakepay webhook", () => {
  function event(id: string) {
    return JSON.stringify({ id, type: "charge.succeeded", data: { object: { id: "ch_forged", status: "succeeded", amount: 1, reference: "inv_0003" } } });
  }

  it("rejects a webhook with a bad signature and changes nothing", async () => {
    const body = event("evt_forged");
    const now = new Date();
    const badSig = signPayload("not-the-secret", Math.floor(now.getTime() / 1000), body);
    expect(await handleFakepayWebhook(prisma, { rawBody: body, signature: badSig, secret: WEBHOOK_SECRET, now })).toEqual({ status: 400, body: "invalid signature" });
    expect(await handleFakepayWebhook(prisma, { rawBody: body, signature: null, secret: WEBHOOK_SECRET, now })).toMatchObject({ status: 400 });
    expect((await prisma.invoice.findUniqueOrThrow({ where: { id: "inv_0003" } })).status).toBe("open");
    expect(await prisma.webhookEvent.count()).toBe(0);
  });

  it("ignores a replayed event id", async () => {
    const body = event("evt_replay");
    const now = new Date();
    const sig = signPayload(WEBHOOK_SECRET, Math.floor(now.getTime() / 1000), body);
    expect(await handleFakepayWebhook(prisma, { rawBody: body, signature: sig, secret: WEBHOOK_SECRET, now })).toEqual({ status: 200, body: "ok" });
    expect(await handleFakepayWebhook(prisma, { rawBody: body, signature: sig, secret: WEBHOOK_SECRET, now })).toEqual({ status: 200, body: "duplicate" });
    expect(await prisma.activity.count({ where: { invoiceId: "inv_0003", kind: "invoice.paid" } })).toBe(1);
  });

  it("the fakepay HTTP API enforces idempotency keys", async () => {
    const post = (key: string, amount: number) =>
      fetch(`${world.fakepay.url}/v1/charges`, {
        method: "POST",
        headers: { "content-type": "application/json", authorization: `Bearer ${API_KEY}`, "idempotency-key": key },
        body: JSON.stringify({ amount, currency: "USD", reference: "inv_x", card: OK_CARD }),
      });
    const a = await post("same", 100);
    const b = await post("same", 100);
    const c = await post("same", 200);
    expect([a.status, b.status, c.status]).toEqual([200, 200, 409]);
    expect(b.headers.get("idempotent-replayed")).toBe("true");
    expect((await a.json()).id).toBe((await b.json()).id);
    expect((await fetch(`${world.fakepay.url}/v1/charges`)).status).toBe(401);
  });
});
