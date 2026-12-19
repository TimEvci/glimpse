"use server";

import { revalidatePath } from "next/cache";
import { redirect } from "next/navigation";
import type { FieldErrors } from "@/server/customers";
import { prisma } from "@/server/db";
import { fakepayClient } from "@/server/fakepay-client";
import { createInvoice, readInvoiceForm, validateInvoice, type InvoiceFormInput } from "@/server/invoices";
import { payInvoice } from "@/server/payments";
import { requireUser } from "@/server/session";

export type InvoiceFormState = { fieldErrors?: FieldErrors; formError?: string; values?: InvoiceFormInput; submission?: number };

export async function createInvoiceAction(prev: InvoiceFormState, form: FormData): Promise<InvoiceFormState> {
  const user = await requireUser();
  const input = readInvoiceForm(form);
  const submission = (prev.submission ?? 0) + 1;
  const parsed = validateInvoice(input);
  if (!parsed.ok) return { fieldErrors: parsed.fieldErrors, values: input, submission };
  const result = await createInvoice(prisma, user.team.id, parsed.value, new Date());
  if (!result.ok) return { fieldErrors: result.fieldErrors, formError: result.formError, values: input, submission };
  revalidatePath("/invoices");
  redirect(`/invoices/${result.invoice.id}?created=1`);
}

export type PayState = { error?: string; chargeId?: string };

export async function payInvoiceAction(invoiceId: string, _prev: PayState, form: FormData): Promise<PayState> {
  const user = await requireUser();
  const result = await payInvoice(prisma, fakepayClient(), { teamId: user.team.id, invoiceId, card: String(form.get("card") ?? "") });
  revalidatePath(`/invoices/${invoiceId}`);
  return result.ok ? { chargeId: result.chargeId } : { error: result.error };
}
