"use client";

import Link from "next/link";
import { useActionState } from "react";
import { SubmitButton } from "@/components/app/submit-button";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Field, FieldError, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { loginAction, type AuthState } from "../actions";

export function LoginForm({ next }: { next?: string }) {
  const [state, action] = useActionState<AuthState, FormData>(loginAction, {});
  const err = state.fieldErrors ?? {};
  return (
    <Card>
      <CardHeader>
        <CardTitle>Sign in</CardTitle>
        <CardDescription>Use your Quayside email and password.</CardDescription>
      </CardHeader>
      <CardContent>
        <form action={action} noValidate>
          <input type="hidden" name="next" value={next ?? ""} />
          <FieldGroup>
            {state.formError && (
              <Alert variant="destructive" role="alert">
                <AlertDescription>{state.formError}</AlertDescription>
              </Alert>
            )}
            <Field data-invalid={!!err.email}>
              <FieldLabel htmlFor="email">Email</FieldLabel>
              <Input id="email" name="email" type="email" autoComplete="email" defaultValue={state.values?.email} aria-invalid={!!err.email} />
              <FieldError>{err.email}</FieldError>
            </Field>
            <Field data-invalid={!!err.password}>
              <FieldLabel htmlFor="password">Password</FieldLabel>
              <Input id="password" name="password" type="password" autoComplete="current-password" aria-invalid={!!err.password} />
              <FieldError>{err.password}</FieldError>
            </Field>
            <SubmitButton pendingLabel="Signing in…">Sign in</SubmitButton>
            <p className="text-center text-sm text-muted-foreground">
              New to Quayside?{" "}
              <Link href="/signup" className="underline underline-offset-4">
                Start a 14-day trial
              </Link>
            </p>
          </FieldGroup>
        </form>
      </CardContent>
    </Card>
  );
}
