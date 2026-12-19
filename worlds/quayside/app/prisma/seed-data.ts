import type { PrismaClient } from "../src/generated/prisma/client";
import { computeDueDates, dateToDb } from "../src/lib/dates";
import { invoiceTotals } from "../src/lib/money";
import { hashPassword } from "../src/server/password";

export const SEED_EPOCH = new Date("2026-12-01T09:00:00.000Z");
export const SEED_PASSWORD = "quayside-pass-1";

const MIN = 60_000;
const HOUR = 60 * MIN;
const DAY = 24 * HOUR;
const at = (offsetMs: number) => new Date(SEED_EPOCH.getTime() + offsetMs);

export const SEED_USERS = [
  { id: "usr_admin", name: "Ada Admin", email: "admin@quayside.test", role: "admin", teamId: "team_demo", salt: "5eed0000000000000000000000000001" },
  { id: "usr_member", name: "Max Member", email: "member@quayside.test", role: "member", teamId: "team_demo", salt: "5eed0000000000000000000000000002" },
  { id: "usr_trial", name: "Tess Trial", email: "trial@quayside.test", role: "admin", teamId: "team_trial", salt: "5eed0000000000000000000000000003" },
] as const;

const CUSTOMERS = [
  { id: "cus_01", teamId: "team_demo", name: "Kelp & Kiln Ceramics", email: "billing@kelp-kiln.test", timeZone: "Pacific/Auckland", currency: "NZD" },
  { id: "cus_02", teamId: "team_demo", name: "Brackish Labs", email: "ap@brackish.test", timeZone: "America/Los_Angeles", currency: "USD" },
  { id: "cus_03", teamId: "team_demo", name: "Lanternfish Freight", email: "accounts@lanternfish.test", timeZone: "Europe/Berlin", currency: "EUR" },
  { id: "cus_04", teamId: "team_demo", name: "Saltmarsh Bakery", email: "hello@saltmarsh.test", timeZone: "America/St_Johns", currency: "CAD" },
  { id: "cus_05", teamId: "team_demo", name: "Driftwood Analytics", email: "finance@driftwood.test", timeZone: "Asia/Tokyo", currency: "USD" },
  { id: "cus_06", teamId: "team_demo", name: "Pebblebrook Print Co", email: "orders@pebblebrook.test", timeZone: "UTC", currency: "GBP" },
  { id: "cus_11", teamId: "team_trial", name: "Fogbank Coffee", email: "owner@fogbank.test", timeZone: "UTC", currency: "USD" },
];

type SeedInvoice = {
  n: number;
  customerId: string;
  issuedAt: number;
  netDays: number;
  taxRateBp: number;
  paidAt?: number;
  lines: [string, number, number][];
};

const INVOICES: SeedInvoice[] = [
  { n: 1, customerId: "cus_01", issuedAt: -40 * DAY, netDays: 14, taxRateBp: 1500, paidAt: -30 * DAY, lines: [["Glaze kiln maintenance", 1000, 42000], ["Replacement elements", 4000, 3850]] },
  { n: 2, customerId: "cus_02", issuedAt: -35 * DAY, netDays: 30, taxRateBp: 0, paidAt: -10 * DAY, lines: [["Sensor calibration", 12500, 9500]] },
  { n: 3, customerId: "cus_03", issuedAt: -28 * DAY, netDays: 14, taxRateBp: 1900, lines: [["Route planning workshop", 2000, 75000], ["Travel", 1000, 18990]] },
  { n: 4, customerId: "cus_04", issuedAt: -21 * DAY, netDays: 7, taxRateBp: 1300, paidAt: -15 * DAY, lines: [["Seasonal menu design", 1000, 120000]] },
  { n: 5, customerId: "cus_05", issuedAt: -18 * DAY, netDays: 14, taxRateBp: 1000, lines: [["Dashboard audit", 6500, 14000]] },
  { n: 6, customerId: "cus_06", issuedAt: -14 * DAY, netDays: 30, taxRateBp: 2000, paidAt: -2 * DAY, lines: [["Letterpress run", 500000, 37], ["Setup fee", 1000, 6000]] },
  { n: 7, customerId: "cus_01", issuedAt: -10 * DAY, netDays: 7, taxRateBp: 1500, lines: [["Studio photography", 3000, 22500]] },
  { n: 8, customerId: "cus_02", issuedAt: -7 * DAY, netDays: 14, taxRateBp: 0, lines: [["Lab notebook licences", 25000, 1200], ["Onboarding call", 1500, 15000]] },
  { n: 9, customerId: "cus_03", issuedAt: -5 * DAY, netDays: 30, taxRateBp: 1900, lines: [["Customs paperwork", 8000, 4500]] },
  { n: 10, customerId: "cus_04", issuedAt: -3 * DAY, netDays: 14, taxRateBp: 1300, lines: [["Bread oven inspection", 1000, 31000]] },
  { n: 11, customerId: "cus_05", issuedAt: -2 * DAY, netDays: 30, taxRateBp: 1000, lines: [["Quarterly report", 1000, 98000], ["Data cleanup", 7250, 11000]] },
  { n: 12, customerId: "cus_06", issuedAt: -1 * DAY, netDays: 14, taxRateBp: 2000, lines: [["Poster proofs", 12000, 850]] },
  { n: 13, customerId: "cus_02", issuedAt: -20 * MIN, netDays: 14, taxRateBp: 0, lines: [["Pipette rack rental", 3000, 4200]] },
  { n: 14, customerId: "cus_03", issuedAt: -5 * MIN, netDays: 7, taxRateBp: 1900, lines: [["Pallet relabelling", 40000, 125]] },
];

const TRIAL_INVOICES: SeedInvoice[] = [
  { n: 1, customerId: "cus_11", issuedAt: -2 * DAY, netDays: 14, taxRateBp: 0, lines: [["Espresso machine service", 1000, 18000]] },
];

export const SEED_INVOICE_IDS = {
  openForPay: "inv_0010",
  openForLive: "inv_0011",
  openForDouble: "inv_0012",
  openForDecline: "inv_0009",
  overdue: "inv_0003",
  recent: "inv_0014",
};

function invoiceId(teamId: string, n: number) {
  return teamId === "team_demo" ? `inv_${String(n).padStart(4, "0")}` : `inv_t${String(n).padStart(3, "0")}`;
}

function buildInvoice(teamId: string, inv: SeedInvoice) {
  const customer = CUSTOMERS.find((c) => c.id === inv.customerId)!;
  const issuedAt = at(inv.issuedAt);
  const due = computeDueDates(issuedAt, customer.timeZone, inv.netDays);
  const lines = inv.lines.map(([description, quantityMilli, unitPriceCents]) => ({ description, quantityMilli, unitPriceCents }));
  const totals = invoiceTotals(lines, inv.taxRateBp);
  const id = invoiceId(teamId, inv.n);
  return {
    invoice: {
      id,
      teamId,
      customerId: customer.id,
      number: `INV-${String(inv.n).padStart(4, "0")}`,
      status: inv.paidAt === undefined ? "open" : "paid",
      currency: customer.currency,
      issueDate: dateToDb(due.issueDate),
      netDays: inv.netDays,
      dueDate: dateToDb(due.dueDate),
      dueAt: due.dueAt,
      taxRateBp: inv.taxRateBp,
      subtotalCents: totals.subtotalCents,
      taxCents: totals.taxCents,
      totalCents: totals.totalCents,
      paidAt: inv.paidAt === undefined ? null : at(inv.paidAt),
      createdAt: issuedAt,
      updatedAt: inv.paidAt === undefined ? issuedAt : at(inv.paidAt),
    },
    lines: lines.map((l, i) => ({
      id: `${id}_l${i + 1}`,
      invoiceId: id,
      position: i + 1,
      description: l.description,
      quantityMilli: l.quantityMilli,
      unitPriceCents: l.unitPriceCents,
      amountCents: totals.lineAmounts[i],
    })),
    payment:
      inv.paidAt === undefined
        ? null
        : {
            id: `pay_${id}`,
            invoiceId: id,
            chargeId: `ch_seed_${id}`,
            idempotencyKey: `seed-${id}`,
            amountCents: totals.totalCents,
            status: "succeeded",
            createdAt: at(inv.paidAt),
          },
    activities: [
      { id: `act_${id}_created`, teamId, kind: "invoice.created", message: `Invoice INV-${String(inv.n).padStart(4, "0")} created for ${customer.name}`, invoiceId: id, createdAt: issuedAt },
      ...(inv.paidAt === undefined
        ? []
        : [{ id: `act_${id}_paid`, teamId, kind: "invoice.paid", message: `Invoice INV-${String(inv.n).padStart(4, "0")} paid by ${customer.name}`, invoiceId: id, createdAt: at(inv.paidAt) }]),
    ],
  };
}

export async function seedDatabase(prisma: PrismaClient) {
  const savedBugs = process.env.QUAYSIDE_BUGS;
  delete process.env.QUAYSIDE_BUGS;
  try {
    await prisma.$executeRawUnsafe(
      `TRUNCATE "Job", "WebhookEvent", "Activity", "Payment", "LineItem", "Invoice", "Customer", "session", "account", "verification", "user", "Team" RESTART IDENTITY CASCADE`,
    );
    const demo = INVOICES.map((i) => buildInvoice("team_demo", i));
    const trial = TRIAL_INVOICES.map((i) => buildInvoice("team_trial", i));
    const all = [...demo, ...trial];
    await prisma.team.createMany({
      data: [
        { id: "team_demo", name: "Harborline Studio", plan: "pro", trialStartedAt: at(-60 * DAY), invoiceSeq: INVOICES.length, createdAt: at(-60 * DAY) },
        { id: "team_trial", name: "Tidewater Joinery", plan: "trial", trialStartedAt: at(-3 * DAY), invoiceSeq: TRIAL_INVOICES.length, createdAt: at(-3 * DAY) },
      ],
    });
    for (const u of SEED_USERS) {
      await prisma.user.create({
        data: { id: u.id, name: u.name, email: u.email, emailVerified: true, role: u.role, teamId: u.teamId, createdAt: at(-60 * DAY), updatedAt: at(-60 * DAY) },
      });
      await prisma.account.create({
        data: {
          id: `acc_${u.id}`,
          accountId: u.id,
          providerId: "credential",
          userId: u.id,
          password: await hashPassword(SEED_PASSWORD, u.salt),
          createdAt: at(-60 * DAY),
          updatedAt: at(-60 * DAY),
        },
      });
    }
    await prisma.customer.createMany({ data: CUSTOMERS.map((c) => ({ ...c, createdAt: at(-60 * DAY) })) });
    await prisma.invoice.createMany({ data: all.map((a) => a.invoice) });
    await prisma.lineItem.createMany({ data: all.flatMap((a) => a.lines) });
    await prisma.payment.createMany({ data: all.flatMap((a) => (a.payment ? [a.payment] : [])) });
    await prisma.activity.createMany({ data: all.flatMap((a) => a.activities) });
  } finally {
    if (savedBugs !== undefined) process.env.QUAYSIDE_BUGS = savedBugs;
  }
}
