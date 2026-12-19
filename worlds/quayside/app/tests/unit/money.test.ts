import { describe, expect, it } from "vitest";
import { formatMoney, formatQuantity, invoiceTotals, lineAmountCents, parseMoneyToCents, parseQuantityToMilli, taxCents } from "@/lib/money";

describe("money", () => {
  it("rounds line amounts half up to the cent", () => {
    expect(lineAmountCents({ quantityMilli: 1500, unitPriceCents: 333 })).toBe(500);
    expect(lineAmountCents({ quantityMilli: 1000, unitPriceCents: 1999 })).toBe(1999);
    expect(lineAmountCents({ quantityMilli: 500, unitPriceCents: 1 })).toBe(1);
    expect(lineAmountCents({ quantityMilli: 499, unitPriceCents: 1 })).toBe(0);
    expect(lineAmountCents({ quantityMilli: 500000, unitPriceCents: 37 })).toBe(18500);
  });

  it("computes tax on the subtotal in basis points", () => {
    expect(taxCents(10000, 1900)).toBe(1900);
    expect(taxCents(1005, 1000)).toBe(101);
    expect(taxCents(1004, 1000)).toBe(100);
    expect(taxCents(0, 2500)).toBe(0);
  });

  it("totals an invoice", () => {
    const t = invoiceTotals(
      [
        { quantityMilli: 2000, unitPriceCents: 75000 },
        { quantityMilli: 1000, unitPriceCents: 18990 },
      ],
      1900,
    );
    expect(t).toEqual({ lineAmounts: [150000, 18990], subtotalCents: 168990, taxCents: 32108, totalCents: 201098 });
  });

  it("parses decimal input strictly", () => {
    expect(parseMoneyToCents("12.34")).toBe(1234);
    expect(parseMoneyToCents("12.3")).toBe(1230);
    expect(parseMoneyToCents("12")).toBe(1200);
    expect(parseMoneyToCents("12.345")).toBeNull();
    expect(parseMoneyToCents("-1")).toBeNull();
    expect(parseMoneyToCents("1e3")).toBeNull();
    expect(parseMoneyToCents("")).toBeNull();
    expect(parseQuantityToMilli("1.5")).toBe(1500);
    expect(parseQuantityToMilli("0.001")).toBe(1);
  });

  it("formats amounts and quantities", () => {
    expect(formatMoney(201098, "EUR")).toBe("€2,010.98");
    expect(formatMoney(5950, "USD")).toBe("$59.50");
    expect(formatQuantity(1500)).toBe("1.5");
    expect(formatQuantity(2000)).toBe("2");
    expect(formatQuantity(7250)).toBe("7.25");
  });
});
