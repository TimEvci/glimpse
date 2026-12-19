import { headers } from "next/headers";
import { redirect } from "next/navigation";
import { cache } from "react";
import { auth } from "./auth";
import { prisma } from "./db";

export type CurrentUser = {
  id: string;
  name: string;
  email: string;
  role: "admin" | "member";
  team: { id: string; name: string; plan: string; trialStartedAt: Date; logoUpdatedAt: Date | null };
};

export const getCurrentUser = cache(async (): Promise<CurrentUser | null> => {
  const session = await auth.api.getSession({ headers: await headers() });
  if (!session) return null;
  const user = await prisma.user.findUnique({
    where: { id: session.user.id },
    include: { team: { select: { id: true, name: true, plan: true, trialStartedAt: true, logoUpdatedAt: true } } },
  });
  if (!user || !user.team) return null;
  return { id: user.id, name: user.name, email: user.email, role: user.role === "admin" ? "admin" : "member", team: user.team };
});

export async function requireUser(): Promise<CurrentUser> {
  const user = await getCurrentUser();
  if (!user) redirect("/login");
  return user;
}

export async function requireAdmin(): Promise<CurrentUser> {
  const user = await requireUser();
  if (user.role !== "admin") redirect("/dashboard?denied=settings");
  return user;
}
