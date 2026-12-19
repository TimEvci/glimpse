import { ArrowDownIcon, ArrowUpIcon, ArrowUpDownIcon } from "lucide-react";
import type { Metadata } from "next";
import Link from "next/link";
import { PageHeader } from "@/components/app/page-header";
import { displayStatus, StatusBadge } from "@/components/app/status-badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { cn } from "@/lib/utils";
import { dateFromDb, formatIsoDate } from "@/lib/dates";
import { formatMoney } from "@/lib/money";
import { prisma } from "@/server/db";
import { listInvoices, parseInvoiceQuery, STATUS_FILTERS, type InvoiceQuery, type SortKey } from "@/server/invoices";
import { requireUser } from "@/server/session";

export const metadata: Metadata = { title: "Invoices" };

function href(q: InvoiceQuery, patch: Partial<InvoiceQuery>) {
  const next = { ...q, ...patch };
  const p = new URLSearchParams();
  if (next.status !== "all") p.set("status", next.status);
  if (next.q) p.set("q", next.q);
  if (next.sort !== "number" || next.dir !== "desc") {
    p.set("sort", next.sort);
    p.set("dir", next.dir);
  }
  const s = p.toString();
  return s ? `/invoices?${s}` : "/invoices";
}

function SortHeader({ q, k, label, className }: { q: InvoiceQuery; k: SortKey; label: string; className?: string }) {
  const active = q.sort === k;
  const nextDir = active && q.dir === "asc" ? "desc" : "asc";
  const Icon = !active ? ArrowUpDownIcon : q.dir === "asc" ? ArrowUpIcon : ArrowDownIcon;
  return (
    <TableHead aria-sort={active ? (q.dir === "asc" ? "ascending" : "descending") : "none"} className={className}>
      <Link href={href(q, { sort: k, dir: nextDir })} className="inline-flex items-center gap-1 hover:text-foreground">
        {label}
        <Icon className="size-3.5" />
      </Link>
    </TableHead>
  );
}

const STATUS_LABELS: Record<string, string> = { all: "All", open: "Open", overdue: "Overdue", processing: "Processing", paid: "Paid" };

export default async function InvoicesPage({ searchParams }: PageProps<"/invoices">) {
  const user = await requireUser();
  const q = parseInvoiceQuery(await searchParams);
  const now = new Date();
  const invoices = await listInvoices(prisma, user.team.id, q, now);
  return (
    <>
      <PageHeader
        title="Invoices"
        description={`${invoices.length} ${invoices.length === 1 ? "invoice" : "invoices"}`}
        actions={
          <Button asChild>
            <Link href="/invoices/new">New invoice</Link>
          </Button>
        }
      />
      <div className="flex flex-col gap-3 md:flex-row md:items-center md:justify-between">
        <nav aria-label="Filter by status" className="flex flex-wrap gap-1">
          {STATUS_FILTERS.map((s) => (
            <Button key={s} asChild size="sm" variant={q.status === s ? "default" : "outline"}>
              <Link href={href(q, { status: s })} aria-current={q.status === s ? "page" : undefined}>
                {STATUS_LABELS[s]}
              </Link>
            </Button>
          ))}
        </nav>
        <form action="/invoices" className="flex gap-2" role="search">
          {q.status !== "all" && <input type="hidden" name="status" value={q.status} />}
          <Input name="q" defaultValue={q.q} placeholder="Search number or customer" aria-label="Search invoices" className="md:w-64" />
          <Button type="submit" variant="secondary">
            Search
          </Button>
        </form>
      </div>
      <Card className="hidden py-0 md:block">
        <CardContent className="px-0">
          <Table>
            <TableHeader>
              <TableRow>
                <SortHeader q={q} k="number" label="Number" className="pl-4" />
                <SortHeader q={q} k="customer" label="Customer" />
                <SortHeader q={q} k="due" label="Due" />
                <SortHeader q={q} k="status" label="Status" />
                <SortHeader q={q} k="total" label="Total" className="pr-4 text-right" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {invoices.length === 0 && (
                <TableRow>
                  <TableCell colSpan={5} className="py-8 text-center text-muted-foreground">
                    No invoices match.
                  </TableCell>
                </TableRow>
              )}
              {invoices.map((inv) => (
                <TableRow key={inv.id} data-invoice={inv.number}>
                  <TableCell className="pl-4 font-medium">
                    <Link href={`/invoices/${inv.id}`} className="underline-offset-4 hover:underline">
                      {inv.number}
                    </Link>
                  </TableCell>
                  <TableCell>{inv.customer.name}</TableCell>
                  <TableCell>{formatIsoDate(dateFromDb(inv.dueDate))}</TableCell>
                  <TableCell>
                    <StatusBadge status={displayStatus(inv.status, inv.dueAt, now)} />
                  </TableCell>
                  <TableCell className={cn("pr-4 text-right tabular-nums")}>{formatMoney(inv.totalCents, inv.currency)}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </CardContent>
      </Card>
      <ul className="flex flex-col gap-2 md:hidden" aria-label="Invoices">
        {invoices.length === 0 && <li className="py-8 text-center text-muted-foreground">No invoices match.</li>}
        {invoices.map((inv) => (
          <li key={inv.id}>
            <Link href={`/invoices/${inv.id}`} className="block">
              <Card className="gap-1 py-3">
                <CardContent className="flex items-center justify-between gap-2 px-4">
                  <div className="min-w-0">
                    <div className="font-medium">{inv.number}</div>
                    <div className="truncate text-sm text-muted-foreground">{inv.customer.name}</div>
                  </div>
                  <div className="flex flex-col items-end gap-1">
                    <span className="tabular-nums">{formatMoney(inv.totalCents, inv.currency)}</span>
                    <StatusBadge status={displayStatus(inv.status, inv.dueAt, now)} />
                  </div>
                </CardContent>
              </Card>
            </Link>
          </li>
        ))}
      </ul>
    </>
  );
}
