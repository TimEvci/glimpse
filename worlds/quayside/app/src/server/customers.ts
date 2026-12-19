import { z } from "zod";
import { isValidTimeZone } from "@/lib/dates";
import type { Db } from "./db";

export const CURRENCIES = ["USD", "EUR", "GBP", "NZD", "CAD"] as const;

export const TIME_ZONES = [
  "UTC",
  "America/Los_Angeles",
  "America/New_York",
  "America/St_Johns",
  "Europe/London",
  "Europe/Berlin",
  "Asia/Kolkata",
  "Asia/Tokyo",
  "Australia/Sydney",
  "Pacific/Auckland",
  "Pacific/Kiritimati",
  "Pacific/Pago_Pago",
] as const;

export const customerSchema = z.object({
  name: z.string().trim().min(2, "Name must have at least 2 characters").max(80, "Name must have at most 80 characters"),
  email: z.string().trim().toLowerCase().pipe(z.email("Enter a valid email address")),
  timeZone: z.string().refine(isValidTimeZone, "Choose a valid time zone"),
  currency: z.enum(CURRENCIES, { error: "Choose a currency" }),
});

export type CustomerInput = z.infer<typeof customerSchema>;

export type FieldErrors = Record<string, string>;

export function zodFieldErrors(error: z.ZodError): FieldErrors {
  const out: FieldErrors = {};
  for (const issue of error.issues) {
    const key = issue.path.join(".");
    if (!out[key]) out[key] = issue.message;
  }
  return out;
}

export async function createCustomer(db: Db, teamId: string, input: CustomerInput) {
  const existing = await db.customer.findUnique({ where: { teamId_email: { teamId, email: input.email } } });
  if (existing) return { ok: false as const, fieldErrors: { email: "A customer with this email already exists" } };
  const customer = await db.customer.create({ data: { ...input, teamId } });
  return { ok: true as const, customer };
}

export function listCustomers(db: Db, teamId: string) {
  return db.customer.findMany({
    where: { teamId },
    orderBy: { name: "asc" },
    include: { _count: { select: { invoices: true } } },
  });
}
