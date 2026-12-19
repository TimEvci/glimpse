import type { Metadata } from "next";
import Link from "next/link";
import { PageHeader } from "@/components/app/page-header";
import { Button } from "@/components/ui/button";
import { canCreateInvoices, trialInfo } from "@/lib/trial";
import { prisma } from "@/server/db";
import { requireUser } from "@/server/session";
import { InvoiceForm } from "./invoice-form";

export const metadata: Metadata = { title: "New invoice" };

export default async function NewInvoicePage() {
  const user = await requireUser();
  const customers = await prisma.customer.findMany({
    where: { teamId: user.team.id },
    orderBy: { name: "asc" },
    select: { id: true, name: true, currency: true, timeZone: true },
  });
  const allowed = canCreateInvoices(trialInfo(user.team.plan, user.team.trialStartedAt, new Date()));
  return (
    <>
      <PageHeader title="New invoice" description="The issue date is today in the customer's time zone." />
      {customers.length === 0 ? (
        <div className="flex flex-col items-start gap-2">
          <p className="text-sm text-muted-foreground">Add a customer first.</p>
          <Button asChild>
            <Link href="/customers">Go to customers</Link>
          </Button>
        </div>
      ) : (
        <InvoiceForm customers={customers} disabledReason={allowed ? undefined : "Your trial has ended. Upgrade to create new invoices."} />
      )}
    </>
  );
}
