"use client";

import Image from "next/image";
import { useActionState } from "react";
import { SubmitButton } from "@/components/app/submit-button";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Field, FieldDescription, FieldError, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { uploadLogoAction, type LogoState } from "./actions";

export function LogoForm({ logoUrl }: { logoUrl: string | null }) {
  const [state, action] = useActionState<LogoState, FormData>(uploadLogoAction, {});
  return (
    <form action={action} className="flex flex-col gap-4">
      {logoUrl && (
        <Image src={logoUrl} alt="Current team logo" width={96} height={96} unoptimized className="size-24 rounded-md border object-contain" data-logo />
      )}
      <Field data-invalid={!!state.error}>
        <FieldLabel htmlFor="logo">Team logo</FieldLabel>
        <Input id="logo" name="logo" type="file" accept="image/png,image/jpeg,image/webp,image/gif" aria-invalid={!!state.error} />
        <FieldDescription>PNG, JPEG, WebP or GIF, up to 5 MB. It is resized to fit 256 × 256.</FieldDescription>
        <FieldError>{state.error}</FieldError>
      </Field>
      {state.ok && (
        <Alert>
          <AlertDescription>Logo saved ({state.size}).</AlertDescription>
        </Alert>
      )}
      <SubmitButton pendingLabel="Uploading…" className="self-start">
        Upload logo
      </SubmitButton>
    </form>
  );
}
