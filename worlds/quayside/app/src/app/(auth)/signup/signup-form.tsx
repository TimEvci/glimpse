"use client";

import Link from "next/link";
import { useActionState } from "react";
import { SubmitButton } from "@/components/app/submit-button";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Field, FieldError, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { signupAction, type AuthState } from "../actions";

const FIELDS = [
  { name: "name", label: "Your name", type: "text", autoComplete: "name" },
  { name: "teamName", label: "Team name", type: "text", autoComplete: "organization" },
  { name: "email", label: "Email", type: "email", autoComplete: "email" },
  { name: "password", label: "Password", type: "password", autoComplete: "new-password" },
] as const;

export function SignupForm() {
  const [state, action] = useActionState<AuthState, FormData>(signupAction, {});
  const err = state.fieldErrors ?? {};
  return (
    <Card>
      <CardHeader>
        <CardTitle>Start your trial</CardTitle>
        <CardDescription>14 days free. No card needed.</CardDescription>
      </CardHeader>
      <CardContent>
        <form action={action} noValidate>
          <FieldGroup>
            {state.formError && (
              <Alert variant="destructive" role="alert">
                <AlertDescription>{state.formError}</AlertDescription>
              </Alert>
            )}
            {FIELDS.map((f) => (
              <Field key={f.name} data-invalid={!!err[f.name]}>
                <FieldLabel htmlFor={f.name}>{f.label}</FieldLabel>
                <Input
                  id={f.name}
                  name={f.name}
                  type={f.type}
                  autoComplete={f.autoComplete}
                  defaultValue={f.name === "password" ? undefined : state.values?.[f.name]}
                  aria-invalid={!!err[f.name]}
                />
                <FieldError>{err[f.name]}</FieldError>
              </Field>
            ))}
            <SubmitButton pendingLabel="Creating account…">Create account</SubmitButton>
            <p className="text-center text-sm text-muted-foreground">
              Have an account?{" "}
              <Link href="/login" className="underline underline-offset-4">
                Sign in
              </Link>
            </p>
          </FieldGroup>
        </form>
      </CardContent>
    </Card>
  );
}
