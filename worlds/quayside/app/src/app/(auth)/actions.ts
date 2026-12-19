"use server";

import { APIError } from "better-auth/api";
import { headers } from "next/headers";
import { redirect } from "next/navigation";
import { z } from "zod";
import { auth } from "@/server/auth";
import { zodFieldErrors, type FieldErrors } from "@/server/customers";
import { prisma } from "@/server/db";

export type AuthState = { fieldErrors?: FieldErrors; formError?: string; values?: Record<string, string> };

const loginSchema = z.object({
  email: z.string().trim().toLowerCase().pipe(z.email("Enter a valid email address")),
  password: z.string().min(1, "Enter your password"),
});

function safeNext(value: FormDataEntryValue | null) {
  const v = typeof value === "string" ? value : "";
  return v.startsWith("/") && !v.startsWith("//") ? v : "/dashboard";
}

export async function loginAction(_prev: AuthState, form: FormData): Promise<AuthState> {
  const values = { email: String(form.get("email") ?? "") };
  const parsed = loginSchema.safeParse({ email: form.get("email"), password: form.get("password") });
  if (!parsed.success) return { fieldErrors: zodFieldErrors(parsed.error), values };
  try {
    await auth.api.signInEmail({ body: parsed.data, headers: await headers() });
  } catch (e) {
    if (e instanceof APIError) return { formError: "The email or password is not correct.", values };
    throw e;
  }
  redirect(safeNext(form.get("next")));
}

const signupSchema = z.object({
  name: z.string().trim().min(2, "Name must have at least 2 characters").max(80),
  teamName: z.string().trim().min(2, "Team name must have at least 2 characters").max(80),
  email: z.string().trim().toLowerCase().pipe(z.email("Enter a valid email address")),
  password: z.string().min(10, "Password must have at least 10 characters").max(128),
});

export async function signupAction(_prev: AuthState, form: FormData): Promise<AuthState> {
  const values = { name: String(form.get("name") ?? ""), teamName: String(form.get("teamName") ?? ""), email: String(form.get("email") ?? "") };
  const parsed = signupSchema.safeParse(Object.fromEntries(form));
  if (!parsed.success) return { fieldErrors: zodFieldErrors(parsed.error), values };
  const { name, email, password, teamName } = parsed.data;
  if (await prisma.user.findUnique({ where: { email } })) return { fieldErrors: { email: "An account with this email already exists" }, values };
  let userId: string;
  try {
    const result = await auth.api.signUpEmail({ body: { name, email, password }, headers: await headers() });
    userId = result.user.id;
  } catch (e) {
    if (e instanceof APIError) return { formError: e.message || "Sign up failed.", values };
    throw e;
  }
  const now = new Date();
  await prisma.$transaction(async (tx) => {
    const team = await tx.team.create({ data: { name: teamName, plan: "trial", trialStartedAt: now, createdAt: now } });
    await tx.user.update({ where: { id: userId }, data: { role: "admin", teamId: team.id } });
  });
  redirect("/dashboard");
}

export async function logoutAction() {
  await auth.api.signOut({ headers: await headers() });
  redirect("/login");
}
