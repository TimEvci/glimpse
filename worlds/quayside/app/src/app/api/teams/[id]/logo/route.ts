import { prisma } from "@/server/db";
import { getCurrentUser } from "@/server/session";

export async function GET(_req: Request, ctx: RouteContext<"/api/teams/[id]/logo">) {
  const { id } = await ctx.params;
  const user = await getCurrentUser();
  if (!user || user.team.id !== id) return new Response("not found", { status: 404 });
  const team = await prisma.team.findUnique({ where: { id }, select: { logo: true } });
  if (!team?.logo) return new Response("not found", { status: 404 });
  return new Response(new Uint8Array(team.logo), { headers: { "content-type": "image/png", "cache-control": "private, max-age=31536000, immutable" } });
}
