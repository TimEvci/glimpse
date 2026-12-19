"use client";

import { useActionState } from "react";
import { SubmitButton } from "@/components/app/submit-button";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Field, FieldLabel } from "@/components/ui/field";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { useClientBugs } from "@/components/app/bugs-context";
import { payInvoiceAction, type PayState } from "../actions";

export function PayForm({ invoiceId, cards, amount }: { invoiceId: string; cards: [string, string][]; amount: string }) {
  const { doubleCharge } = useClientBugs();
  const [state, action] = useActionState<PayState, FormData>(payInvoiceAction.bind(null, invoiceId), {});
  return (
    <form action={action} className="flex flex-col gap-3">
      <Field>
        <FieldLabel htmlFor="card">Test card</FieldLabel>
        <Select name="card" defaultValue={cards[0][0]}>
          <SelectTrigger id="card" className="w-full">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {cards.map(([value, label]) => (
              <SelectItem key={value} value={value}>
                {label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </Field>
      {state.error && (
        <Alert variant="destructive" role="alert">
          <AlertDescription>{state.error}</AlertDescription>
        </Alert>
      )}
      <SubmitButton pendingLabel="Paying…" keepEnabled={doubleCharge}>Pay {amount}</SubmitButton>
    </form>
  );
}
