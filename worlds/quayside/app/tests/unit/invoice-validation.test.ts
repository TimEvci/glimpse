import { describe, expect, it } from "vitest";
import { parseInvoiceQuery, readInvoiceForm, validateInvoice } from "@/server/invoices";

function form(entries: Record<string, string>) {
  const fd = new FormData();
  for (const [k, v] of Object.entries(entries)) fd.set(k, v);
  return fd;
}

describe("invoice form", () => {
  it("reads line items in index order and drops blank rows", () => {
    const input = readInvoiceForm(
      form({
        customerId: "cus_1",
        netDays: "14",
        taxRate: "19",
        "lines.2.description": "B",
        "lines.2.quantity": "1",
        "lines.2.unitPrice": "5",
        "lines.0.description": "A",
        "lines.0.quantity": "2",
        "lines.0.unitPrice": "1.50",
        "lines.1.description": "",
        "lines.1.quantity": "",
        "lines.1.unitPrice": "",
      }),
    );
    expect(input.lines.map((l) => l.description)).toEqual(["A", "B"]);
  });

  it("validates and converts to cents and basis points", () => {
    const r = validateInvoice({ customerId: "c", netDays: "30", taxRate: "7.5", lines: [{ description: "Work", quantity: "1.5", unitPrice: "100" }] });
    expect(r).toEqual({ ok: true, value: { customerId: "c", netDays: 30, taxRateBp: 750, lines: [{ description: "Work", quantityMilli: 1500, unitPriceCents: 10000 }] } });
  });

  it("returns an error per field", () => {
    const r = validateInvoice({ customerId: "", netDays: "3", taxRate: "x", lines: [{ description: "", quantity: "0", unitPrice: "1.234" }] });
    expect(r.ok).toBe(false);
    if (r.ok) return;
    expect(Object.keys(r.fieldErrors).sort()).toEqual(["customerId", "lines.0.description", "lines.0.quantity", "lines.0.unitPrice", "netDays", "taxRate"]);
    expect(validateInvoice({ customerId: "c", netDays: "7", taxRate: "0", lines: [] })).toMatchObject({ ok: false, fieldErrors: { lines: "Add at least one line item" } });
  });

  it("parses list query params with safe defaults", () => {
    expect(parseInvoiceQuery({})).toEqual({ sort: "number", dir: "desc", status: "all", q: "" });
    expect(parseInvoiceQuery({ sort: "due", status: "overdue", q: " kelp " })).toEqual({ sort: "due", dir: "asc", status: "overdue", q: "kelp" });
    expect(parseInvoiceQuery({ sort: "drop table", dir: "sideways", status: "x" })).toEqual({ sort: "number", dir: "desc", status: "all", q: "" });
  });
});
