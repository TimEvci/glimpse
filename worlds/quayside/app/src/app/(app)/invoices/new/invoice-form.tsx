"use client";

import { PlusIcon, Trash2Icon } from "lucide-react";
import { useActionState, useState } from "react";
import { SubmitButton } from "@/components/app/submit-button";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardFooter, CardHeader, CardTitle } from "@/components/ui/card";
import { Field, FieldError, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { formatMoney, invoiceTotals, parseDecimal, parseMoneyToCents, parseQuantityToMilli } from "@/lib/money";
import { createInvoiceAction, type InvoiceFormState } from "../actions";

type CustomerOption = { id: string; name: string; currency: string; timeZone: string };

function preview(form: HTMLFormElement | null, currency: string) {
  if (!form) return null;
  const fd = new FormData(form);
  const lines: { quantityMilli: number; unitPriceCents: number }[] = [];
  for (const [k] of fd.entries()) {
    const m = /^lines\.(\d+)\.quantity$/.exec(k);
    if (!m) continue;
    const q = parseQuantityToMilli(String(fd.get(`lines.${m[1]}.quantity`) ?? ""));
    const p = parseMoneyToCents(String(fd.get(`lines.${m[1]}.unitPrice`) ?? ""));
    if (q !== null && p !== null) lines.push({ quantityMilli: q, unitPriceCents: p });
  }
  const tax = parseDecimal(String(fd.get("taxRate") ?? "0") || "0", 2) ?? 0;
  const t = invoiceTotals(lines, tax);
  return { subtotal: formatMoney(t.subtotalCents, currency), tax: formatMoney(t.taxCents, currency), total: formatMoney(t.totalCents, currency) };
}

type Props = { customers: CustomerOption[]; disabledReason?: string };

export function InvoiceForm(props: Props) {
  const [state, action] = useActionState<InvoiceFormState, FormData>(createInvoiceAction, {});
  return <InvoiceFormBody key={state.submission ?? 0} {...props} state={state} action={action} />;
}

function InvoiceFormBody({ customers, disabledReason, state, action }: Props & { state: InvoiceFormState; action: (fd: FormData) => void }) {
  const initialLines = state.values?.lines.length ? state.values.lines : [{ description: "", quantity: "1", unitPrice: "" }];
  const [rows, setRows] = useState(() => initialLines.map((_, i) => i));
  const [nextId, setNextId] = useState(initialLines.length);
  const [customerId, setCustomerId] = useState(state.values?.customerId ?? "");
  const [formEl, setFormEl] = useState<HTMLFormElement | null>(null);
  const [, setTick] = useState(0);
  const currency = customers.find((c) => c.id === customerId)?.currency ?? "USD";
  const totals = preview(formEl, currency);
  const err = state.fieldErrors ?? {};
  const v = state.values;

  return (
    <form
      ref={setFormEl}
      action={action}
      noValidate
      onInput={() => setTick((t) => t + 1)}
      className="flex flex-col gap-4"
    >
      {(state.formError || disabledReason) && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{state.formError ?? disabledReason}</AlertDescription>
        </Alert>
      )}
      <Card>
        <CardHeader>
          <CardTitle>Details</CardTitle>
        </CardHeader>
        <CardContent>
          <FieldGroup className="grid gap-4 md:grid-cols-3">
            <Field data-invalid={!!err.customerId}>
              <FieldLabel htmlFor="customerId">Customer</FieldLabel>
              <Select name="customerId" defaultValue={v?.customerId} onValueChange={(val) => { setCustomerId(val); setTick((t) => t + 1); }}>
                <SelectTrigger id="customerId" aria-invalid={!!err.customerId} className="w-full">
                  <SelectValue placeholder="Choose a customer" />
                </SelectTrigger>
                <SelectContent>
                  {customers.map((c) => (
                    <SelectItem key={c.id} value={c.id}>
                      {c.name}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <FieldError>{err.customerId}</FieldError>
            </Field>
            <Field data-invalid={!!err.netDays}>
              <FieldLabel htmlFor="netDays">Payment terms</FieldLabel>
              <Select name="netDays" defaultValue={v?.netDays || "14"}>
                <SelectTrigger id="netDays" aria-invalid={!!err.netDays} className="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {[7, 14, 30, 60].map((d) => (
                    <SelectItem key={d} value={String(d)}>
                      Net {d} days
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              <FieldError>{err.netDays}</FieldError>
            </Field>
            <Field data-invalid={!!err.taxRate}>
              <FieldLabel htmlFor="taxRate">Tax rate (%)</FieldLabel>
              <Input id="taxRate" name="taxRate" inputMode="decimal" defaultValue={v?.taxRate ?? "0"} aria-invalid={!!err.taxRate} />
              <FieldError>{err.taxRate}</FieldError>
            </Field>
          </FieldGroup>
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>Line items</CardTitle>
        </CardHeader>
        <CardContent className="flex flex-col gap-4">
          {err.lines && (
            <p role="alert" className="text-sm text-destructive">
              {err.lines}
            </p>
          )}
          {rows.map((rowId, i) => {
            const initial = initialLines[rowId];
            return (
              <fieldset key={rowId} className="grid gap-3 rounded-lg border p-3 md:grid-cols-[1fr_8rem_10rem_auto] md:items-start" aria-label={`Line ${i + 1}`}>
                <Field data-invalid={!!err[`lines.${i}.description`]}>
                  <FieldLabel htmlFor={`line-${rowId}-description`}>Description</FieldLabel>
                  <Input id={`line-${rowId}-description`} name={`lines.${i}.description`} defaultValue={initial?.description} aria-invalid={!!err[`lines.${i}.description`]} />
                  <FieldError>{err[`lines.${i}.description`]}</FieldError>
                </Field>
                <Field data-invalid={!!err[`lines.${i}.quantity`]}>
                  <FieldLabel htmlFor={`line-${rowId}-quantity`}>Quantity</FieldLabel>
                  <Input id={`line-${rowId}-quantity`} name={`lines.${i}.quantity`} inputMode="decimal" defaultValue={initial?.quantity ?? "1"} aria-invalid={!!err[`lines.${i}.quantity`]} />
                  <FieldError>{err[`lines.${i}.quantity`]}</FieldError>
                </Field>
                <Field data-invalid={!!err[`lines.${i}.unitPrice`]}>
                  <FieldLabel htmlFor={`line-${rowId}-unitPrice`}>Unit price</FieldLabel>
                  <Input id={`line-${rowId}-unitPrice`} name={`lines.${i}.unitPrice`} inputMode="decimal" defaultValue={initial?.unitPrice} aria-invalid={!!err[`lines.${i}.unitPrice`]} />
                  <FieldError>{err[`lines.${i}.unitPrice`]}</FieldError>
                </Field>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  className="md:mt-6"
                  aria-label={`Remove line ${i + 1}`}
                  disabled={rows.length === 1}
                  onClick={() => {
                    setRows((r) => r.filter((x) => x !== rowId));
                    setTick((t) => t + 1);
                  }}
                >
                  <Trash2Icon />
                </Button>
              </fieldset>
            );
          })}
          <Button
            type="button"
            variant="outline"
            className="self-start"
            onClick={() => {
              setRows((r) => [...r, nextId]);
              setNextId((n) => n + 1);
            }}
          >
            <PlusIcon /> Add line
          </Button>
        </CardContent>
        <CardFooter className="flex flex-col items-end gap-1 border-t text-sm">
          <div>
            Subtotal <span className="tabular-nums" data-total="subtotal">{totals?.subtotal ?? "—"}</span>
          </div>
          <div>
            Tax <span className="tabular-nums" data-total="tax">{totals?.tax ?? "—"}</span>
          </div>
          <div className="text-base font-semibold">
            Total <span className="tabular-nums" data-total="total">{totals?.total ?? "—"}</span>
          </div>
        </CardFooter>
      </Card>
      <div className="flex justify-end">
        <SubmitButton pendingLabel="Creating…" disabled={!!disabledReason}>
          Create invoice
        </SubmitButton>
      </div>
    </form>
  );
}
