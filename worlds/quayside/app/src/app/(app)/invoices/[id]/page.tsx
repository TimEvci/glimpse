import type { Metadata } from "next";
import Link from "next/link";
import { notFound } from "next/navigation";
import { PageHeader } from "@/components/app/page-header";
import { RelativeTime } from "@/components/app/relative-time";
import { displayStatus, StatusBadge } from "@/components/app/status-badge";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Table, TableBody, TableCell, TableFooter, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { dateFromDb, formatInstant, formatIsoDate } from "@/lib/dates";
import { formatMoney, formatQuantity } from "@/lib/money";
import { prisma } from "@/server/db";
import { getInvoice } from "@/server/invoices";
import { TEST_CARDS } from "@/server/payments";
import { requireUser } from "@/server/session";
import { PayForm } from "./pay-form";

export async function generateMetadata({ params }: PageProps<"/invoices/[id]">): Promise<Metadata> {
  const { id } = await params;
  return { title: `Invoice ${id}` };
}

export default async function InvoicePage({ params, searchParams }: PageProps<"/invoices/[id]">) {
  const user = await requireUser();
  const { id } = await params;
  const { created } = await searchParams;
  const invoice = await getInvoice(prisma, user.team.id, id);
  if (!invoice) notFound();
  const now = new Date();
  const status = displayStatus(invoice.status, invoice.dueAt, now);
  const money = (c: number) => formatMoney(c, invoice.currency);
  return (
    <>
      <PageHeader
        title={invoice.number}
        description={invoice.customer.name}
        actions={
          <Button asChild variant="outline">
            <Link href="/invoices">All invoices</Link>
          </Button>
        }
      />
      {created && (
        <Alert>
          <AlertDescription>Invoice {invoice.number} was created.</AlertDescription>
        </Alert>
      )}
      <div className="grid gap-4 lg:grid-cols-[1fr_20rem]">
        <div className="flex flex-col gap-4">
          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2">
                Status <StatusBadge status={status} />
              </CardTitle>
              <CardDescription>
                Created <RelativeTime iso={invoice.createdAt.toISOString()} serverNow={now.getTime()} />
              </CardDescription>
            </CardHeader>
            <CardContent>
              <dl className="grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
                <div>
                  <dt className="text-muted-foreground">Issue date</dt>
                  <dd data-field="issue-date">{formatIsoDate(dateFromDb(invoice.issueDate))}</dd>
                </div>
                <div>
                  <dt className="text-muted-foreground">Due date (net {invoice.netDays})</dt>
                  <dd data-field="due-date">{formatIsoDate(dateFromDb(invoice.dueDate))}</dd>
                </div>
                <div>
                  <dt className="text-muted-foreground">Overdue after</dt>
                  <dd>{formatInstant(invoice.dueAt, invoice.customer.timeZone)}</dd>
                </div>
                <div>
                  <dt className="text-muted-foreground">Customer time zone</dt>
                  <dd>{invoice.customer.timeZone}</dd>
                </div>
                {invoice.paidAt && (
                  <div>
                    <dt className="text-muted-foreground">Paid</dt>
                    <dd>
                      <RelativeTime iso={invoice.paidAt.toISOString()} serverNow={now.getTime()} />
                    </dd>
                  </div>
                )}
              </dl>
            </CardContent>
          </Card>
          <Card className="py-0">
            <CardContent className="px-0">
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead className="pl-4">Item</TableHead>
                    <TableHead className="text-right">Qty</TableHead>
                    <TableHead className="hidden text-right sm:table-cell">Unit price</TableHead>
                    <TableHead className="pr-4 text-right">Amount</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {invoice.lines.map((l) => (
                    <TableRow key={l.id}>
                      <TableCell className="pl-4 whitespace-normal">{l.description}</TableCell>
                      <TableCell className="text-right tabular-nums">{formatQuantity(l.quantityMilli)}</TableCell>
                      <TableCell className="hidden text-right tabular-nums sm:table-cell">{money(l.unitPriceCents)}</TableCell>
                      <TableCell className="pr-4 text-right tabular-nums">{money(l.amountCents)}</TableCell>
                    </TableRow>
                  ))}
                </TableBody>
                <TableFooter>
                  <TableRow>
                    <TableCell colSpan={3} className="pl-4 text-right max-sm:hidden">Subtotal</TableCell>
                    <TableCell colSpan={2} className="pl-4 text-right sm:hidden">Subtotal</TableCell>
                    <TableCell className="pr-4 text-right tabular-nums">{money(invoice.subtotalCents)}</TableCell>
                  </TableRow>
                  <TableRow>
                    <TableCell colSpan={3} className="pl-4 text-right max-sm:hidden">Tax ({invoice.taxRateBp / 100}%)</TableCell>
                    <TableCell colSpan={2} className="pl-4 text-right sm:hidden">Tax ({invoice.taxRateBp / 100}%)</TableCell>
                    <TableCell className="pr-4 text-right tabular-nums">{money(invoice.taxCents)}</TableCell>
                  </TableRow>
                  <TableRow className="font-semibold">
                    <TableCell colSpan={3} className="pl-4 text-right max-sm:hidden">Total</TableCell>
                    <TableCell colSpan={2} className="pl-4 text-right sm:hidden">Total</TableCell>
                    <TableCell className="pr-4 text-right tabular-nums" data-total="invoice">
                      {money(invoice.totalCents)}
                    </TableCell>
                  </TableRow>
                </TableFooter>
              </Table>
            </CardContent>
          </Card>
        </div>
        <div className="flex flex-col gap-4">
          <Card>
            <CardHeader>
              <CardTitle>Payment</CardTitle>
              <CardDescription>Payments go through the local Fakepay test provider.</CardDescription>
            </CardHeader>
            <CardContent>
              {invoice.status === "paid" ? (
                <p className="text-sm" data-payment-state="paid">
                  Paid in full.
                </p>
              ) : invoice.status === "processing" ? (
                <p className="text-sm" data-payment-state="processing">
                  Payment is processing. This page updates when it is confirmed.
                </p>
              ) : (
                <PayForm invoiceId={invoice.id} amount={money(invoice.totalCents)} cards={Object.entries(TEST_CARDS)} />
              )}
            </CardContent>
          </Card>
          {invoice.payments.length > 0 && (
            <Card>
              <CardHeader>
                <CardTitle>Payment attempts</CardTitle>
              </CardHeader>
              <CardContent>
                <ul className="divide-y text-sm">
                  {invoice.payments.map((p) => (
                    <li key={p.id} className="flex justify-between py-2" data-charge={p.chargeId}>
                      <span className="font-mono text-xs">{p.chargeId}</span>
                      <span>{p.status}</span>
                    </li>
                  ))}
                </ul>
              </CardContent>
            </Card>
          )}
        </div>
      </div>
    </>
  );
}
