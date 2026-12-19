import { createHash } from "node:crypto";

export const DECLINED_CARD = "4000000000000002";
export const VALID_CARDS = new Set(["4242424242424242", DECLINED_CARD]);

export type ChargeRequest = { amount: number; currency: string; reference: string; card: string };

export type Charge = {
  id: string;
  object: "charge";
  amount: number;
  currency: string;
  reference: string;
  status: "succeeded" | "failed";
  failure_code: string | null;
  created: number;
  idempotency_key: string;
};

export type CreateResult =
  | { kind: "created"; charge: Charge }
  | { kind: "replayed"; charge: Charge }
  | { kind: "conflict"; message: string }
  | { kind: "invalid"; message: string };

export function validateChargeRequest(body: unknown): ChargeRequest | string {
  if (typeof body !== "object" || body === null) return "body must be a JSON object";
  const b = body as Record<string, unknown>;
  if (!Number.isInteger(b.amount) || (b.amount as number) <= 0) return "amount must be a positive integer";
  if (typeof b.currency !== "string" || !/^[A-Z]{3}$/.test(b.currency)) return "currency must be a 3-letter code";
  if (typeof b.reference !== "string" || !b.reference) return "reference is required";
  if (typeof b.card !== "string" || !VALID_CARDS.has(b.card)) return "unknown test card";
  return { amount: b.amount as number, currency: b.currency, reference: b.reference, card: b.card };
}

function fingerprint(req: ChargeRequest): string {
  return createHash("sha256").update(JSON.stringify([req.amount, req.currency, req.reference, req.card])).digest("hex");
}

export function createChargeStore(now: () => number = () => Date.now()) {
  let seq = 0;
  const byKey = new Map<string, { fingerprint: string; charge: Charge }>();
  const charges: Charge[] = [];
  return {
    create(idempotencyKey: string, body: unknown): CreateResult {
      if (!idempotencyKey) return { kind: "invalid", message: "Idempotency-Key header is required" };
      const req = validateChargeRequest(body);
      if (typeof req === "string") return { kind: "invalid", message: req };
      const fp = fingerprint(req);
      const prior = byKey.get(idempotencyKey);
      if (prior) {
        if (prior.fingerprint !== fp) return { kind: "conflict", message: "Idempotency-Key was reused with a different request" };
        return { kind: "replayed", charge: prior.charge };
      }
      seq += 1;
      const declined = req.card === DECLINED_CARD;
      const charge: Charge = {
        id: `ch_${String(seq).padStart(6, "0")}`,
        object: "charge",
        amount: req.amount,
        currency: req.currency,
        reference: req.reference,
        status: declined ? "failed" : "succeeded",
        failure_code: declined ? "card_declined" : null,
        created: Math.floor(now() / 1000),
        idempotency_key: idempotencyKey,
      };
      byKey.set(idempotencyKey, { fingerprint: fp, charge });
      charges.push(charge);
      return { kind: "created", charge };
    },
    list(reference?: string): Charge[] {
      return reference ? charges.filter((c) => c.reference === reference) : [...charges];
    },
    reset() {
      seq = 0;
      byKey.clear();
      charges.length = 0;
    },
  };
}

export type ChargeStore = ReturnType<typeof createChargeStore>;
