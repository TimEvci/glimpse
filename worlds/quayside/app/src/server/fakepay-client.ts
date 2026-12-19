import { env } from "@/lib/env";

export type Charge = {
  id: string;
  object: "charge";
  amount: number;
  currency: string;
  reference: string;
  status: "succeeded" | "failed";
  failure_code: string | null;
  created: number;
};

export type FakepayClient = {
  createCharge(input: { amount: number; currency: string; reference: string; card: string }, idempotencyKey: string): Promise<Charge>;
};

export function fakepayClient(baseUrl = env.fakepayApiUrl, apiKey = env.fakepayApiKey): FakepayClient {
  return {
    async createCharge(input, idempotencyKey) {
      const res = await fetch(`${baseUrl}/v1/charges`, {
        method: "POST",
        headers: { "content-type": "application/json", authorization: `Bearer ${apiKey}`, "idempotency-key": idempotencyKey },
        body: JSON.stringify(input),
      });
      if (!res.ok) throw new Error(`fakepay ${res.status}: ${await res.text()}`);
      return (await res.json()) as Charge;
    },
  };
}
