import type { Metadata } from "next";
import { PageHeader } from "@/components/app/page-header";
import { Card, CardContent } from "@/components/ui/card";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { localDate, formatIsoDate } from "@/lib/dates";
import { CURRENCIES, listCustomers, TIME_ZONES } from "@/server/customers";
import { prisma } from "@/server/db";
import { requireUser } from "@/server/session";
import { CustomerDialog } from "./customer-dialog";

export const metadata: Metadata = { title: "Customers" };

export default async function CustomersPage() {
  const user = await requireUser();
  const customers = await listCustomers(prisma, user.team.id);
  const now = new Date();
  return (
    <>
      <PageHeader
        title="Customers"
        description={`${customers.length} ${customers.length === 1 ? "customer" : "customers"}`}
        actions={<CustomerDialog timeZones={TIME_ZONES} currencies={CURRENCIES} />}
      />
      <Card className="py-0">
        <CardContent className="px-0">
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="pl-4">Name</TableHead>
                <TableHead className="hidden md:table-cell">Email</TableHead>
                <TableHead className="hidden sm:table-cell">Time zone</TableHead>
                <TableHead>Today there</TableHead>
                <TableHead className="pr-4 text-right">Invoices</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {customers.map((c) => (
                <TableRow key={c.id} data-customer={c.name}>
                  <TableCell className="pl-4 font-medium">
                    {c.name}
                    <div className="text-xs text-muted-foreground md:hidden">{c.email}</div>
                  </TableCell>
                  <TableCell className="hidden md:table-cell">{c.email}</TableCell>
                  <TableCell className="hidden sm:table-cell">{c.timeZone}</TableCell>
                  <TableCell>{formatIsoDate(localDate(now, c.timeZone))}</TableCell>
                  <TableCell className="pr-4 text-right tabular-nums">{c._count.invoices}</TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        </CardContent>
      </Card>
    </>
  );
}
