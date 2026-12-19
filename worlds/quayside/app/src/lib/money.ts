export type Line = { quantityMilli: number; unitPriceCents: number };

export const MAX_QUANTITY_MILLI = 10_000_000;
export const MAX_UNIT_PRICE_CENTS = 10_000_000;
export const MAX_TOTAL_CENTS = 2_000_000_000;

function roundHalfUpDiv(numerator: bigint, denominator: bigint): bigint {
  const negative = numerator < BigInt(0);
  const abs = negative ? -numerator : numerator;
  const q = (abs * BigInt(2) + denominator) / (denominator * BigInt(2));
  return negative ? -q : q;
}

export function lineAmountCents(line: Line): number {
  return Number(roundHalfUpDiv(BigInt(line.quantityMilli) * BigInt(line.unitPriceCents), BigInt(1000)));
}

export function taxCents(subtotalCents: number, taxRateBp: number): number {
  return Number(roundHalfUpDiv(BigInt(subtotalCents) * BigInt(taxRateBp), BigInt(10000)));
}

export type Totals = { lineAmounts: number[]; subtotalCents: number; taxCents: number; totalCents: number };

export function invoiceTotals(lines: Line[], taxRateBp: number): Totals {
  const lineAmounts = lines.map(lineAmountCents);
  const subtotalCents = lineAmounts.reduce((a, b) => a + b, 0);
  const tax = taxCents(subtotalCents, taxRateBp);
  return { lineAmounts, subtotalCents, taxCents: tax, totalCents: subtotalCents + tax };
}

export function parseDecimal(input: string, scale: number): number | null {
  const s = input.trim();
  const m = /^(\d{1,12})(?:\.(\d+))?$/.exec(s);
  if (!m) return null;
  const frac = m[2] ?? "";
  if (frac.length > scale) return null;
  return Number(m[1]) * 10 ** scale + Number(frac.padEnd(scale, "0") || "0");
}

export function parseMoneyToCents(input: string): number | null {
  return parseDecimal(input, 2);
}

export function parseQuantityToMilli(input: string): number | null {
  return parseDecimal(input, 3);
}

export function formatMoney(cents: number, currency: string, locale = "en-US"): string {
  return new Intl.NumberFormat(locale, { style: "currency", currency }).format(cents / 100);
}

export function formatQuantity(quantityMilli: number): string {
  const whole = Math.trunc(quantityMilli / 1000);
  const frac = String(quantityMilli % 1000).padStart(3, "0").replace(/0+$/, "");
  return frac ? `${whole}.${frac}` : String(whole);
}
