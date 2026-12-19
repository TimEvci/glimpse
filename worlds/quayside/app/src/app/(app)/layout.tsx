import { cookies } from "next/headers";
import { AppSidebar } from "@/components/app/app-sidebar";
import { BugsProvider } from "@/components/app/bugs-context";
import { LiveEvents } from "@/components/app/live-events";
import { ThemeToggle } from "@/components/app/theme-toggle";
import { TrialBanner } from "@/components/app/trial-banner";
import { Separator } from "@/components/ui/separator";
import { SidebarInset, SidebarProvider, SidebarTrigger } from "@/components/ui/sidebar";
import { bugOn } from "@/lib/bugs";
import { trialInfo } from "@/lib/trial";
import { requireUser } from "@/server/session";

export default async function AppLayout({ children }: LayoutProps<"/">) {
  const user = await requireUser();
  const sidebarCookie = (await cookies()).get("sidebar_state")?.value;
  const trial = trialInfo(user.team.plan, user.team.trialStartedAt, new Date());
  const logoUrl = user.team.logoUpdatedAt ? `/api/teams/${user.team.id}/logo?v=${user.team.logoUpdatedAt.getTime()}` : null;
  return (
    <BugsProvider bugs={{ staleRelativeTime: bugOn("stale_relative_time"), doubleCharge: bugOn("double_charge") }}>
      <SidebarProvider defaultOpen={sidebarCookie !== "false"}>
        <AppSidebar user={{ name: user.name, email: user.email, role: user.role, teamName: user.team.name, logoUrl }} />
        <SidebarInset>
          <header className="sticky top-0 z-10 flex h-14 shrink-0 items-center gap-2 border-b bg-background/95 px-4 backdrop-blur">
            <SidebarTrigger className="-ml-1" />
            <Separator orientation="vertical" className="mr-2 data-[orientation=vertical]:h-4" />
            <span className="truncate text-sm font-medium">{user.team.name}</span>
            <div className="ml-auto">
              <ThemeToggle />
            </div>
          </header>
          <main className="flex flex-1 flex-col gap-4 p-4 md:p-6">
            <TrialBanner info={trial} />
            {children}
          </main>
        </SidebarInset>
      </SidebarProvider>
      <LiveEvents />
    </BugsProvider>
  );
}
