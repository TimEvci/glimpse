"use client";

import { PlusIcon } from "lucide-react";
import { useActionState, useState } from "react";
import { toast } from "sonner";
import { SubmitButton } from "@/components/app/submit-button";
import { Button } from "@/components/ui/button";
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger } from "@/components/ui/dialog";
import { Field, FieldError, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { createCustomerAction, type CustomerFormState } from "./actions";

export function CustomerDialog({ timeZones, currencies }: { timeZones: readonly string[]; currencies: readonly string[] }) {
  const [open, setOpen] = useState(false);
  const [state, action] = useActionState<CustomerFormState, FormData>(async (prev, form) => {
    const next = await createCustomerAction(prev, form);
    if (next.ok) {
      setOpen(false);
      toast.success(`Customer ${next.createdName} added`);
    }
    return next;
  }, {});
  const err = state.ok ? {} : (state.fieldErrors ?? {});
  const v = state.ok ? undefined : state.values;
  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogTrigger asChild>
        <Button>
          <PlusIcon /> New customer
        </Button>
      </DialogTrigger>
      <DialogContent>
        <form action={action} noValidate key={state.submission ?? 0}>
          <DialogHeader>
            <DialogTitle>New customer</DialogTitle>
            <DialogDescription>Due dates use the customer&apos;s time zone.</DialogDescription>
          </DialogHeader>
          <FieldGroup className="py-4">
            <Field data-invalid={!!err.name}>
              <FieldLabel htmlFor="name">Name</FieldLabel>
              <Input id="name" name="name" defaultValue={v?.name} aria-invalid={!!err.name} />
              <FieldError>{err.name}</FieldError>
            </Field>
            <Field data-invalid={!!err.email}>
              <FieldLabel htmlFor="email">Billing email</FieldLabel>
              <Input id="email" name="email" type="email" defaultValue={v?.email} aria-invalid={!!err.email} />
              <FieldError>{err.email}</FieldError>
            </Field>
            <div className="grid gap-4 sm:grid-cols-2">
              <Field data-invalid={!!err.timeZone}>
                <FieldLabel htmlFor="timeZone">Time zone</FieldLabel>
                <Select name="timeZone" defaultValue={v?.timeZone || "UTC"}>
                  <SelectTrigger id="timeZone" className="w-full" aria-invalid={!!err.timeZone}>
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {timeZones.map((tz) => (
                      <SelectItem key={tz} value={tz}>
                        {tz}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                <FieldError>{err.timeZone}</FieldError>
              </Field>
              <Field data-invalid={!!err.currency}>
                <FieldLabel htmlFor="currency">Currency</FieldLabel>
                <Select name="currency" defaultValue={v?.currency || "USD"}>
                  <SelectTrigger id="currency" className="w-full" aria-invalid={!!err.currency}>
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {currencies.map((c) => (
                      <SelectItem key={c} value={c}>
                        {c}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                <FieldError>{err.currency}</FieldError>
              </Field>
            </div>
          </FieldGroup>
          <DialogFooter>
            <DialogClose asChild>
              <Button type="button" variant="outline">
                Cancel
              </Button>
            </DialogClose>
            <SubmitButton pendingLabel="Saving…">Add customer</SubmitButton>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
