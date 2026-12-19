import { ADMIN_STATE, charges, expect, live, mailTo, ready, test } from "./fixtures";

test.use({ storageState: ADMIN_STATE });

test("paying an invoice confirms it live, without a reload, and emails a receipt", async ({ page }) => {
  await page.goto("/invoices/inv_0010");
  await ready(page);
  await live(page);
  await page.evaluate(() => ((window as unknown as { noReload: boolean }).noReload = true));
  await page.getByRole("button", { name: /^Pay / }).click();
  await expect(page.getByText("Invoice INV-0010 paid")).toBeVisible();
  await expect(page.locator('[data-payment-state="paid"]')).toBeVisible();
  await expect(page.locator('[data-status="paid"]')).toBeVisible();
  expect(await page.evaluate(() => (window as unknown as { noReload?: boolean }).noReload)).toBe(true);
  await expect.poll(async () => (await mailTo("hello@saltmarsh.test")).map((m) => m.subject)).toContain("Receipt for INV-0010");
});

test("a declined card shows an error and leaves the button enabled", async ({ page }) => {
  await page.goto("/invoices/inv_0009");
  await ready(page);
  await page.getByRole("combobox", { name: "Test card" }).click();
  await page.getByRole("option", { name: /0002/ }).click();
  await page.getByRole("button", { name: /^Pay / }).click();
  await expect(page.locator("[data-slot=alert]")).toContainText("The card was declined");
  await expect(page.getByRole("button", { name: /^Pay / })).toBeEnabled();
  await ready(page);
});

test("a double click on Pay charges the card once", async ({ page }) => {
  await page.goto("/invoices/inv_0012");
  await ready(page);
  await live(page);
  await page.getByRole("button", { name: /^Pay / }).dblclick();
  await expect(page.locator('[data-payment-state="paid"]')).toBeVisible();
  await page.waitForTimeout(500);
  expect(await charges("inv_0012")).toHaveLength(1);
});

test("a payment made elsewhere shows up live on an open page", async ({ page, context }) => {
  await page.goto("/invoices");
  await ready(page);
  await live(page);
  const other = await context.newPage();
  await other.goto("/invoices/inv_0011");
  await ready(other);
  await other.getByRole("button", { name: /^Pay / }).click();
  await expect(page.getByText("Invoice INV-0011 paid")).toBeVisible();
  await expect(page.locator('tr[data-invoice="INV-0011"] [data-status="paid"]')).toBeVisible();
  await other.close();
});
