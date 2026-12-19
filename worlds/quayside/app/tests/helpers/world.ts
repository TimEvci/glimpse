import http from "node:http";
import type { AddressInfo } from "node:net";
import { seedDatabase } from "../../prisma/seed-data";
import { startFakepay } from "../../services/fakepay/server";
import { startMailcatcher } from "../../services/mailcatcher/server";
import { prisma } from "@/server/db";
import { handleFakepayWebhook } from "@/server/payments";

export const WEBHOOK_SECRET = "whsec_integration";
export const API_KEY = "fk_test_integration";

export async function resetDb() {
  await seedDatabase(prisma);
}

export async function startWebhookReceiver(now: () => Date = () => new Date()) {
  const received: { status: number; body: string }[] = [];
  const server = http.createServer((req, res) => {
    const chunks: Buffer[] = [];
    req.on("data", (c: Buffer) => chunks.push(c));
    req.on("end", async () => {
      const result = await handleFakepayWebhook(prisma, {
        rawBody: Buffer.concat(chunks).toString("utf8"),
        signature: (req.headers["fakepay-signature"] as string | undefined) ?? null,
        secret: WEBHOOK_SECRET,
        now: now(),
      });
      received.push(result);
      res.writeHead(result.status).end(result.body);
    });
  });
  await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
  const port = (server.address() as AddressInfo).port;
  return {
    url: `http://127.0.0.1:${port}/webhook`,
    received,
    close: () => new Promise<void>((r) => server.close(() => r())),
  };
}

export async function startPaymentWorld(opts: { webhookDelayMs?: number } = {}) {
  const receiver = await startWebhookReceiver();
  const fakepay = await startFakepay({ apiKey: API_KEY, webhookSecret: WEBHOOK_SECRET, webhookUrl: receiver.url, webhookDelayMs: opts.webhookDelayMs ?? 10 });
  return {
    receiver,
    fakepay,
    async close() {
      await fakepay.close();
      await receiver.close();
    },
  };
}

export { startMailcatcher };

export async function waitFor<T>(fn: () => Promise<T | undefined | null | false>, timeoutMs = 5_000): Promise<T> {
  const start = Date.now();
  for (;;) {
    const v = await fn();
    if (v) return v;
    if (Date.now() - start > timeoutMs) throw new Error("waitFor timed out");
    await new Promise((r) => setTimeout(r, 20));
  }
}
