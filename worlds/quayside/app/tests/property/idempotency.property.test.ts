import fc from "fast-check";
import { describe, expect, it } from "vitest";
import { createChargeStore } from "../../services/fakepay/core";

const request = fc.record({
  key: fc.constantFrom("k1", "k2", "k3", "k4"),
  amount: fc.constantFrom(1000, 2500),
  reference: fc.constantFrom("inv_a", "inv_b"),
  card: fc.constantFrom("4242424242424242", "4000000000000002"),
});

describe("idempotency properties", () => {
  it("one key never creates more than one charge", () => {
    fc.assert(
      fc.property(fc.array(request, { minLength: 1, maxLength: 40 }), (reqs) => {
        const store = createChargeStore(() => 0);
        const firstBody = new Map<string, string>();
        for (const r of reqs) {
          const res = store.create(r.key, { amount: r.amount, currency: "USD", reference: r.reference, card: r.card });
          const body = JSON.stringify([r.amount, r.reference, r.card]);
          if (!firstBody.has(r.key)) {
            firstBody.set(r.key, body);
            expect(res.kind).toBe("created");
          } else {
            expect(res.kind).toBe(firstBody.get(r.key) === body ? "replayed" : "conflict");
          }
        }
        const charges = store.list();
        expect(charges).toHaveLength(firstBody.size);
        expect(new Set(charges.map((c) => c.idempotency_key)).size).toBe(charges.length);
      }),
    );
  });

  it("a replay returns the very same charge", () => {
    fc.assert(
      fc.property(request, fc.integer({ min: 2, max: 10 }), (r, times) => {
        const store = createChargeStore(() => 0);
        const body = { amount: r.amount, currency: "USD", reference: r.reference, card: r.card };
        const ids = Array.from({ length: times }, () => {
          const res = store.create(r.key, body);
          return res.kind === "created" || res.kind === "replayed" ? res.charge.id : null;
        });
        expect(new Set(ids).size).toBe(1);
        expect(store.list()).toHaveLength(1);
      }),
    );
  });
});
