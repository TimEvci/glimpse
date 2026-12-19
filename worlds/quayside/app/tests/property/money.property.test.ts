import fc from "fast-check";
import { describe, expect, it } from "vitest";
import { invoiceTotals, lineAmountCents, MAX_QUANTITY_MILLI, MAX_UNIT_PRICE_CENTS, taxCents } from "@/lib/money";

const line = fc.record({
  quantityMilli: fc.integer({ min: 1, max: MAX_QUANTITY_MILLI }),
  unitPriceCents: fc.integer({ min: 0, max: MAX_UNIT_PRICE_CENTS }),
});
const lines = fc.array(line, { minLength: 1, maxLength: 20 });
const rate = fc.integer({ min: 0, max: 5000 });

describe("money properties", () => {
  it("a line amount is the exact product rounded to the nearest cent, ties up", () => {
    fc.assert(
      fc.property(line, (l) => {
        const exactTimes1000 = BigInt(l.quantityMilli) * BigInt(l.unitPriceCents);
        const got = BigInt(lineAmountCents(l));
        const diff = got * BigInt(1000) - exactTimes1000;
        expect(diff > BigInt(-500) && diff <= BigInt(500)).toBe(true);
      }),
    );
  });

  it("totals are integers and add up", () => {
    fc.assert(
      fc.property(lines, rate, (ls, r) => {
        const t = invoiceTotals(ls, r);
        expect(Number.isSafeInteger(t.totalCents)).toBe(true);
        expect(t.subtotalCents).toBe(t.lineAmounts.reduce((a, b) => a + b, 0));
        expect(t.totalCents).toBe(t.subtotalCents + t.taxCents);
        expect(t.taxCents).toBe(taxCents(t.subtotalCents, r));
      }),
    );
  });

  it("the order of lines does not change the total", () => {
    fc.assert(
      fc.property(lines, rate, fc.integer(), (ls, r, seed) => {
        const shuffled = [...ls].sort((a, b) => ((a.quantityMilli * 31 + seed) % 7) - ((b.quantityMilli * 31 + seed) % 7));
        expect(invoiceTotals(shuffled, r).totalCents).toBe(invoiceTotals(ls, r).totalCents);
      }),
    );
  });

  it("tax never decreases when the rate rises", () => {
    fc.assert(
      fc.property(fc.integer({ min: 0, max: 2_000_000_000 }), rate, rate, (sub, a, b) => {
        const [lo, hi] = a <= b ? [a, b] : [b, a];
        expect(taxCents(sub, lo)).toBeLessThanOrEqual(taxCents(sub, hi));
      }),
    );
  });
});
