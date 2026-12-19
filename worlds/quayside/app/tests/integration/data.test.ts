import sharp from "sharp";
import { verifyPassword as betterAuthVerify } from "better-auth/crypto";
import { beforeEach, describe, expect, it } from "vitest";
import { SEED_EPOCH, SEED_PASSWORD } from "../../prisma/seed-data";
import { prisma } from "@/server/db";
import { createCustomer } from "@/server/customers";
import { createInvoice, listInvoices, parseInvoiceQuery } from "@/server/invoices";
import { processLogo, saveTeamLogo } from "@/server/logo";
import { resetDb } from "../helpers/world";

async function fingerprint() {
  const tables = ["Team", "user", "account", "Customer", "Invoice", "LineItem", "Payment", "Activity", "Job"];
  const out: Record<string, string> = {};
  for (const t of tables) {
    const rows = await prisma.$queryRawUnsafe<{ h: string }[]>(`SELECT md5(coalesce(string_agg(x::text, '|' ORDER BY x::text), '')) AS h FROM "${t}" x`);
    out[t] = rows[0].h;
  }
  return out;
}

beforeEach(resetDb);

describe("seed", () => {
  it("creates byte-identical data every time", async () => {
    const a = await fingerprint();
    await resetDb();
    expect(await fingerprint()).toEqual(a);
    expect(await prisma.invoice.count()).toBe(15);
  });

  it("stores password hashes that Better Auth accepts", async () => {
    const acc = await prisma.account.findUniqueOrThrow({ where: { id: "acc_usr_admin" } });
    expect(await betterAuthVerify({ hash: acc.password!, password: SEED_PASSWORD })).toBe(true);
    expect(await betterAuthVerify({ hash: acc.password!, password: "wrong-password" })).toBe(false);
  });
});

describe("invoices and customers", () => {
  it("numbers invoices in sequence and computes totals and the due date in the customer's zone", async () => {
    const now = new Date("2026-12-01T20:30:00Z");
    const r = await createInvoice(
      prisma,
      "team_demo",
      { customerId: "cus_01", netDays: 14, taxRateBp: 1500, lines: [{ description: "Clay", quantityMilli: 2500, unitPriceCents: 1999 }] },
      now,
    );
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.invoice).toMatchObject({ number: "INV-0015", subtotalCents: 4998, taxCents: 750, totalCents: 5748, currency: "NZD" });
    expect(r.invoice.issueDate.toISOString().slice(0, 10)).toBe("2026-12-02");
    expect(r.invoice.dueDate.toISOString().slice(0, 10)).toBe("2026-12-16");
    expect(r.invoice.dueAt.toISOString()).toBe("2026-12-16T11:00:00.000Z");
  });

  it("blocks new invoices once the trial has expired", async () => {
    const value = { customerId: "cus_11", netDays: 14, taxRateBp: 0, lines: [{ description: "Beans", quantityMilli: 1000, unitPriceCents: 100 }] };
    expect((await createInvoice(prisma, "team_trial", value, SEED_EPOCH)).ok).toBe(true);
    const expired = await createInvoice(prisma, "team_trial", value, new Date(SEED_EPOCH.getTime() + 11 * 86_400_000));
    expect(expired).toMatchObject({ ok: false, formError: expect.stringContaining("trial has ended") });
  });

  it("sorts and filters the invoice list", async () => {
    const now = SEED_EPOCH;
    const byTotal = await listInvoices(prisma, "team_demo", parseInvoiceQuery({ sort: "total", dir: "desc" }), now);
    expect(byTotal[0].totalCents).toBeGreaterThanOrEqual(byTotal[1].totalCents);
    const overdue = await listInvoices(prisma, "team_demo", parseInvoiceQuery({ status: "overdue" }), now);
    expect(overdue.every((i) => i.status !== "paid" && i.dueAt <= now)).toBe(true);
    const search = await listInvoices(prisma, "team_demo", parseInvoiceQuery({ q: "kelp" }), now);
    expect(search.map((i) => i.number)).toEqual(["INV-0007", "INV-0001"]);
  });

  it("rejects a duplicate customer email per team", async () => {
    const input = { name: "Brackish Labs Two", email: "ap@brackish.test", timeZone: "UTC", currency: "USD" as const };
    expect(await createCustomer(prisma, "team_demo", input)).toMatchObject({ ok: false, fieldErrors: { email: expect.any(String) } });
    expect((await createCustomer(prisma, "team_trial", input)).ok).toBe(true);
  });
});

describe("logo upload", () => {
  it("resizes to fit 256 x 256 and stores a PNG", async () => {
    const big = await sharp({ create: { width: 1000, height: 500, channels: 3, background: "#1e6091" } }).jpeg().toBuffer();
    const r = await saveTeamLogo(prisma, "team_demo", big, SEED_EPOCH);
    expect(r).toMatchObject({ ok: true, width: 256, height: 128 });
    const team = await prisma.team.findUniqueOrThrow({ where: { id: "team_demo" } });
    const meta = await sharp(Buffer.from(team.logo!)).metadata();
    expect([meta.format, meta.width, meta.height]).toEqual(["png", 256, 128]);
  });

  it("does not enlarge small images and rejects files that are not images", async () => {
    const small = await sharp({ create: { width: 40, height: 40, channels: 4, background: "#ffffff00" } }).png().toBuffer();
    expect(await processLogo(small)).toMatchObject({ ok: true, width: 40, height: 40 });
    expect(await processLogo(Buffer.from("not an image"))).toMatchObject({ ok: false });
  });
});
