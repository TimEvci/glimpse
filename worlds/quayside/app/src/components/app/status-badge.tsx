import { Badge } from "@/components/ui/badge";

export type DisplayStatus = "open" | "overdue" | "processing" | "paid";

export function displayStatus(status: string, dueAt: Date, now: Date): DisplayStatus {
  if (status === "paid") return "paid";
  if (now.getTime() >= dueAt.getTime()) return "overdue";
  return status === "processing" ? "processing" : "open";
}

const LABELS: Record<DisplayStatus, string> = { open: "Open", overdue: "Overdue", processing: "Processing", paid: "Paid" };

export function StatusBadge({ status }: { status: DisplayStatus }) {
  const variant = status === "paid" ? "default" : status === "overdue" ? "destructive" : status === "processing" ? "secondary" : "outline";
  return (
    <Badge variant={variant} data-status={status}>
      {LABELS[status]}
    </Badge>
  );
}
