import type { Metadata } from "next";
import { PageHeader } from "@/components/app/page-header";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { formatIsoDate } from "@/lib/dates";
import { trialInfo } from "@/lib/trial";
import { requireAdmin } from "@/server/session";
import { LogoForm } from "./logo-form";

export const metadata: Metadata = { title: "Settings" };

export default async function SettingsPage() {
  const user = await requireAdmin();
  const trial = trialInfo(user.team.plan, user.team.trialStartedAt, new Date());
  const logoUrl = user.team.logoUpdatedAt ? `/api/teams/${user.team.id}/logo?v=${user.team.logoUpdatedAt.getTime()}` : null;
  return (
    <>
      <PageHeader title="Settings" description="Only admins can change these." />
      <div className="grid gap-4 lg:grid-cols-2">
        <Card>
          <CardHeader>
            <CardTitle>Branding</CardTitle>
            <CardDescription>The logo shows in the sidebar.</CardDescription>
          </CardHeader>
          <CardContent>
            <LogoForm logoUrl={logoUrl} />
          </CardContent>
        </Card>
        <Card>
          <CardHeader>
            <CardTitle>Plan</CardTitle>
          </CardHeader>
          <CardContent className="text-sm" data-plan={trial.state}>
            {trial.state === "pro" && "Pro plan."}
            {trial.state === "active" && `Trial, ${trial.daysLeft} days left. Ends ${formatIsoDate(trial.endsAt.toISOString().slice(0, 10))}.`}
            {trial.state === "expired" && `Trial ended ${formatIsoDate(trial.endsAt.toISOString().slice(0, 10))}.`}
          </CardContent>
        </Card>
      </div>
    </>
  );
}
