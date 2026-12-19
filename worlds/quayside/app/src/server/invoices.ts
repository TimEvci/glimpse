import type { Prisma } from "@/generated/prisma/client";
import { computeDueDates, dateToDb } from "@/lib/dates";
import { MAX_QUANTITY_MILLI, MAX_TOTAL_CENTS, MAX_UNIT_PRICE_CENTS, invoiceTotals, parseDecimal, parseMoneyToCents, parseQuantityToMilli } from "@/lib/money";
import { canCreateInvoices, trialInfo } from "@/lib/trial";
import type { FieldErrors } from "./customers";
import type { Db } from "./db";

export const NET_DAYS = [7, 14, 30, 60] as const;
export const MAX_LINES = 50;

export type InvoiceLineInput = { description: string; quantity: string; unitPrice: string };
export type InvoiceFormInput = { customerId: string; netDays: string; taxRate: string; lines: InvoiceLineInput[] };

export type ParsedInvoice = {
  customerId: string;
  netDays: number;
  taxRateBp: number;
  lines: { description: string; quantityMilli: number; unitPriceCents: number }[];
};

export function readInvoiceForm(form: FormData): InvoiceFormInput {
  const indexes = new Set<number>();
  for (const key of form.keys()) {
    const m = /^lines\.(\d+)\./.exec(key);
    if (m) indexes.add(Number(m[1]));
  }
  const lines = [...indexes]
    .sort((a, b) => a - b)
    .map((i) => ({
      description: String(form.get(`lines.${i}.description`) ?? ""),
      quantity: String(form.get(`lines.${i}.quantity`) ?? ""),
      unitPrice: String(form.get(`lines.${i}.unitPrice`) ?? ""),
    }))
    .filter((l) => l.description.trim() || l.quantity.trim() || l.unitPrice.trim());
  return {
    customerId: String(form.get("customerId") ?? ""),
    netDays: String(form.get("netDays") ?? ""),
    taxRate: String(form.get("taxRate") ?? "0"),
    lines,
  };
}

export function validateInvoice(input: InvoiceFormInput): { ok: true; value: ParsedInvoice } | { ok: false; fieldErrors: FieldErrors } {
  const errors: FieldErrors = {};
  if (!input.customerId) errors.customerId = "Choose a customer";
  const netDays = Number(input.netDays);
  if (!(NET_DAYS as readonly number[]).includes(netDays)) errors.netDays = "Choose payment terms";
  const taxRateBp = parseDecimal(input.taxRate || "0", 2);
  if (taxRateBp === null || taxRateBp > 5000) errors.taxRate = "Tax rate must be a number from 0 to 50";
  if (input.lines.length === 0) errors.lines = "Add at least one line item";
  if (input.lines.length > MAX_LINES) errors.lines = `Use at most ${MAX_LINES} line items`;
  const lines = input.lines.map((l, i) => {
    const description = l.description.trim();
    if (!description) errors[`lines.${i}.description`] = "Describe the item";
    else if (description.length > 120) errors[`lines.${i}.description`] = "Use at most 120 characters";
    const quantityMilli = parseQuantityToMilli(l.quantity);
    if (quantityMilli === null || quantityMilli <= 0 || quantityMilli > MAX_QUANTITY_MILLI)
      errors[`lines.${i}.quantity`] = "Quantity must be more than 0 and at most 10000, with up to 3 decimals";
    const unitPriceCents = parseMoneyToCents(l.unitPrice);
    if (unitPriceCents === null || unitPriceCents > MAX_UNIT_PRICE_CENTS)
      errors[`lines.${i}.unitPrice`] = "Price must be a number from 0 to 100000, with up to 2 decimals";
    return { description, quantityMilli: quantityMilli ?? 0, unitPriceCents: unitPriceCents ?? 0 };
  });
  if (Object.keys(errors).length === 0) {
    const totals = invoiceTotals(lines, taxRateBp!);
    if (totals.totalCents <= 0) errors.lines = "The invoice total must be more than 0";
    else if (totals.totalCents > MAX_TOTAL_CENTS) errors.lines = "The invoice total is too large";
  }
  if (Object.keys(errors).length > 0) return { ok: false, fieldErrors: errors };
  return { ok: true, value: { customerId: input.customerId, netDays, taxRateBp: taxRateBp!, lines } };
}

export async function createInvoice(db: Db, teamId: string, value: ParsedInvoice, now: Date) {
  return db.$transaction(async (tx) => {
    const team = await tx.team.findUniqueOrThrow({ where: { id: teamId } });
    if (!canCreateInvoices(trialInfo(team.plan, team.trialStartedAt, now)))
      return { ok: false as const, formError: "Your trial has ended. Upgrade to create new invoices." };
    const customer = await tx.customer.findFirst({ where: { id: value.customerId, teamId } });
    if (!customer) return { ok: false as const, fieldErrors: { customerId: "Choose a customer" } as FieldErrors };
    const { invoiceSeq } = await tx.team.update({ where: { id: teamId }, data: { invoiceSeq: { increment: 1 } } });
    const number = `INV-${String(invoiceSeq).padStart(4, "0")}`;
    const due = computeDueDates(now, customer.timeZone, value.netDays);
    const totals = invoiceTotals(value.lines, value.taxRateBp);
    const invoice = await tx.invoice.create({
      data: {
        teamId,
        customerId: customer.id,
        number,
        currency: customer.currency,
        issueDate: dateToDb(due.issueDate),
        netDays: value.netDays,
        dueDate: dateToDb(due.dueDate),
        dueAt: due.dueAt,
        taxRateBp: value.taxRateBp,
        subtotalCents: totals.subtotalCents,
        taxCents: totals.taxCents,
        totalCents: totals.totalCents,
        createdAt: now,
        lines: {
          create: value.lines.map((l, i) => ({ ...l, position: i + 1, amountCents: totals.lineAmounts[i] })),
        },
      },
    });
    await tx.activity.create({
      data: { teamId, kind: "invoice.created", message: `Invoice ${number} created for ${customer.name}`, invoiceId: invoice.id, createdAt: now },
    });
    return { ok: true as const, invoice };
  });
}

export const SORT_KEYS = ["number", "customer", "total", "due", "status"] as const;
export type SortKey = (typeof SORT_KEYS)[number];
export const STATUS_FILTERS = ["all", "open", "overdue", "processing", "paid"] as const;
export type StatusFilter = (typeof STATUS_FILTERS)[number];

export type InvoiceQuery = { sort: SortKey; dir: "asc" | "desc"; status: StatusFilter; q: string };

export function parseInvoiceQuery(params: Record<string, string | string[] | undefined>): InvoiceQuery {
  const one = (k: string) => {
    const v = params[k];
    return Array.isArray(v) ? v[0] : v;
  };
  const sort = (SORT_KEYS as readonly string[]).includes(one("sort") ?? "") ? (one("sort") as SortKey) : "number";
  const dir = one("dir") === "asc" ? "asc" : one("dir") === "desc" ? "desc" : sort === "number" ? "desc" : "asc";
  const status = (STATUS_FILTERS as readonly string[]).includes(one("status") ?? "") ? (one("status") as StatusFilter) : "all";
  return { sort, dir, status, q: (one("q") ?? "").trim().slice(0, 80) };
}

export function listInvoices(db: Db, teamId: string, query: InvoiceQuery, now: Date) {
  const where: Prisma.InvoiceWhereInput = { teamId };
  if (query.status === "overdue") Object.assign(where, { status: { in: ["open", "processing"] }, dueAt: { lte: now } });
  else if (query.status !== "all") where.status = query.status;
  if (query.q)
    where.OR = [
      { number: { contains: query.q, mode: "insensitive" } },
      { customer: { name: { contains: query.q, mode: "insensitive" } } },
    ];
  const orderBy: Prisma.InvoiceOrderByWithRelationInput[] =
    query.sort === "customer"
      ? [{ customer: { name: query.dir } }, { number: "asc" }]
      : query.sort === "total"
        ? [{ totalCents: query.dir }, { number: "asc" }]
        : query.sort === "due"
          ? [{ dueAt: query.dir }, { number: "asc" }]
          : query.sort === "status"
            ? [{ status: query.dir }, { number: "asc" }]
            : [{ number: query.dir }];
  return db.invoice.findMany({ where, orderBy, include: { customer: { select: { name: true, timeZone: true } } } });
}

export function getInvoice(db: Db, teamId: string, id: string) {
  return db.invoice.findFirst({
    where: { id, teamId },
    include: { customer: true, lines: { orderBy: { position: "asc" } }, payments: { orderBy: { createdAt: "asc" } } },
  });
}

export async function dashboardStats(db: Db, teamId: string, now: Date) {
  const monthStart = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), 1));
  const [open, overdue, paidThisMonth, customers] = await Promise.all([
    db.invoice.aggregate({ where: { teamId, status: { in: ["open", "processing"] } }, _count: true, _sum: { totalCents: true } }),
    db.invoice.aggregate({ where: { teamId, status: { in: ["open", "processing"] }, dueAt: { lte: now } }, _count: true, _sum: { totalCents: true } }),
    db.invoice.aggregate({ where: { teamId, status: "paid", paidAt: { gte: monthStart } }, _count: true, _sum: { totalCents: true } }),
    db.customer.count({ where: { teamId } }),
  ]);
  return {
    openCount: open._count,
    overdueCount: overdue._count,
    paidThisMonthCount: paidThisMonth._count,
    customers,
  };
}

export function recentActivity(db: Db, teamId: string, take = 8) {
  return db.activity.findMany({ where: { teamId }, orderBy: [{ createdAt: "desc" }, { id: "desc" }], take });
}
