"use server";

import { revalidatePath } from "next/cache";
import { createCustomer, customerSchema, zodFieldErrors, type FieldErrors } from "@/server/customers";
import { prisma } from "@/server/db";
import { requireUser } from "@/server/session";

export type CustomerFormState = { ok?: boolean; fieldErrors?: FieldErrors; values?: Record<string, string>; createdName?: string; submission?: number };

export async function createCustomerAction(prev: CustomerFormState, form: FormData): Promise<CustomerFormState> {
  const user = await requireUser();
  const submission = (prev.submission ?? 0) + 1;
  const values = {
    name: String(form.get("name") ?? ""),
    email: String(form.get("email") ?? ""),
    timeZone: String(form.get("timeZone") ?? ""),
    currency: String(form.get("currency") ?? ""),
  };
  const parsed = customerSchema.safeParse(values);
  if (!parsed.success) return { fieldErrors: zodFieldErrors(parsed.error), values, submission };
  const result = await createCustomer(prisma, user.team.id, parsed.data);
  if (!result.ok) return { fieldErrors: result.fieldErrors, values, submission };
  revalidatePath("/customers");
  return { ok: true, createdName: result.customer.name, submission };
}
