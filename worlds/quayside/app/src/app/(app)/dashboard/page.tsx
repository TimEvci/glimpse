import type { Metadata } from "next";
import Link from "next/link";
import { Suspense } from "react";
import { PageHeader } from "@/components/app/page-header";
import { RelativeTime } from "@/components/app/relative-time";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { dateFromDb, formatIsoDate } from "@/lib/dates";
import { formatMoney } from "@/lib/money";
import { prisma } from "@/server/db";
import { dashboardStats, recentActivity } from "@/server/invoices";
import { requireUser } from "@/server/session";

export const metadata: Metadata = { title: "Dashboard" };

export default async function DashboardPage({ searchParams }: PageProps<"/dashboard">) {
  const user = await requireUser();
  const now = new Date();
  const { denied } = await searchParams;
  const stats = await dashboardStats(prisma, user.team.id, now);
  const tiles = [
    { label: "Open invoices", value: stats.openCount, href: "/invoices?status=open" },
    { label: "Overdue", value: stats.overdueCount, href: "/invoices?status=overdue" },
    { label: "Paid this month", value: stats.paidThisMonthCount, href: "/invoices?status=paid" },
    { label: "Customers", value: stats.customers, href: "/customers" },
  ];
  return (
    <>
      <PageHeader
        title="Dashboard"
        description={`Welcome back, ${user.name}.`}
        actions={
          <Button asChild>
            <Link href="/invoices/new">New invoice</Link>
          </Button>
        }
      />
      {denied && (
        <Alert variant="destructive">
          <AlertDescription>Only admins can open settings.</AlertDescription>
        </Alert>
      )}
      <div className="grid grid-cols-2 gap-4 lg:grid-cols-4">
        {tiles.map((t) => (
          <Link key={t.label} href={t.href} className="rounded-xl focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none">
            <Card className="h-full transition-colors hover:bg-muted/50">
              <CardHeader>
                <CardDescription>{t.label}</CardDescription>
                <CardTitle className="text-3xl tabular-nums" data-stat={t.label}>
                  {t.value}
                </CardTitle>
              </CardHeader>
            </Card>
          </Link>
        ))}
      </div>
      <div className="grid gap-4 lg:grid-cols-2">
        <Suspense fallback={<PanelSkeleton title="Overdue invoices" />}>
          <OverduePanel teamId={user.team.id} now={now} />
        </Suspense>
        <Suspense fallback={<PanelSkeleton title="Recent activity" />}>
          <ActivityPanel teamId={user.team.id} now={now} />
        </Suspense>
      </div>
    </>
  );
}

function PanelSkeleton({ title }: { title: string }) {
  return (
    <Card data-skeleton>
      <CardHeader>
        <CardTitle>{title}</CardTitle>
      </CardHeader>
      <CardContent className="flex flex-col gap-3">
        {[0, 1, 2, 3].map((i) => (
          <Skeleton key={i} className="h-5 w-full" />
        ))}
      </CardContent>
    </Card>
  );
}

async function OverduePanel({ teamId, now }: { teamId: string; now: Date }) {
  const overdue = await prisma.invoice.findMany({
    where: { teamId, status: { in: ["open", "processing"] }, dueAt: { lte: now } },
    orderBy: [{ dueAt: "asc" }, { number: "asc" }],
    take: 5,
    include: { customer: { select: { name: true } } },
  });
  return (
    <Card>
      <CardHeader>
        <CardTitle>Overdue invoices</CardTitle>
        <CardDescription>Due dates are in each customer&apos;s time zone.</CardDescription>
      </CardHeader>
      <CardContent>
        {overdue.length === 0 ? (
          <p className="text-sm text-muted-foreground">Nothing is overdue.</p>
        ) : (
          <ul className="divide-y">
            {overdue.map((inv) => (
              <li key={inv.id} className="flex items-center justify-between gap-2 py-2 text-sm">
                <Link href={`/invoices/${inv.id}`} className="font-medium underline-offset-4 hover:underline">
                  {inv.number}
                </Link>
                <span className="flex-1 truncate text-muted-foreground">{inv.customer.name}</span>
                <span className="tabular-nums">{formatMoney(inv.totalCents, inv.currency)}</span>
                <span className="hidden text-muted-foreground sm:inline">due {formatIsoDate(dateFromDb(inv.dueDate))}</span>
              </li>
            ))}
          </ul>
        )}
      </CardContent>
    </Card>
  );
}

async function ActivityPanel({ teamId, now }: { teamId: string; now: Date }) {
  const items = await recentActivity(prisma, teamId);
  return (
    <Card>
      <CardHeader>
        <CardTitle>Recent activity</CardTitle>
      </CardHeader>
      <CardContent>
        <ul className="divide-y" data-testid="activity">
          {items.map((a) => (
            <li key={a.id} className="flex items-center justify-between gap-3 py-2 text-sm">
              {a.invoiceId ? (
                <Link href={`/invoices/${a.invoiceId}`} className="truncate underline-offset-4 hover:underline">
                  {a.message}
                </Link>
              ) : (
                <span className="truncate">{a.message}</span>
              )}
              <RelativeTime iso={a.createdAt.toISOString()} serverNow={now.getTime()} className="shrink-0 text-muted-foreground" />
            </li>
          ))}
        </ul>
      </CardContent>
    </Card>
  );
}
