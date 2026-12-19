"use server";

import { revalidatePath } from "next/cache";
import { prisma } from "@/server/db";
import { saveTeamLogo } from "@/server/logo";
import { requireAdmin } from "@/server/session";

export type LogoState = { error?: string; ok?: boolean; size?: string };

export async function uploadLogoAction(_prev: LogoState, form: FormData): Promise<LogoState> {
  const user = await requireAdmin();
  const file = form.get("logo");
  if (!(file instanceof File) || file.size === 0) return { error: "Choose an image file" };
  const result = await saveTeamLogo(prisma, user.team.id, Buffer.from(await file.arrayBuffer()), new Date());
  if (!result.ok) return { error: result.error };
  revalidatePath("/", "layout");
  return { ok: true, size: `${result.width}×${result.height}` };
}
