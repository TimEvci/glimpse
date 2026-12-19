import { env } from "@/lib/env";
import { SIGNATURE_HEADER } from "@/lib/signature";
import { prisma } from "@/server/db";
import { handleFakepayWebhook } from "@/server/payments";

export async function POST(req: Request) {
  const result = await handleFakepayWebhook(prisma, {
    rawBody: await req.text(),
    signature: req.headers.get(SIGNATURE_HEADER),
    secret: env.fakepayWebhookSecret,
    now: new Date(),
  });
  return new Response(result.body, { status: result.status });
}
