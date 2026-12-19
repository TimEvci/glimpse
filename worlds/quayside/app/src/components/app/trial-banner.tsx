import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { formatIsoDate } from "@/lib/dates";
import type { TrialInfo } from "@/lib/trial";

export function TrialBanner({ info }: { info: TrialInfo }) {
  if (info.state === "pro") return null;
  const end = formatIsoDate(info.endsAt.toISOString().slice(0, 10));
  if (info.state === "expired")
    return (
      <Alert variant="destructive" data-trial="expired">
        <AlertTitle>Your trial has ended</AlertTitle>
        <AlertDescription>It ended on {end}. You can still view and collect invoices, but you cannot create new ones.</AlertDescription>
      </Alert>
    );
  return (
    <Alert data-trial="active">
      <AlertTitle>
        Trial: {info.daysLeft} {info.daysLeft === 1 ? "day" : "days"} left
      </AlertTitle>
      <AlertDescription>Your 14-day trial ends on {end}.</AlertDescription>
    </Alert>
  );
}
