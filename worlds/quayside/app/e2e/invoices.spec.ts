import { ADMIN_STATE, expect, ready, test } from "./fixtures";

test.use({ storageState: ADMIN_STATE });

test("the invoice list sorts and filters", async ({ page }) => {
  await page.goto("/invoices");
  await ready(page);
  const numbers = () => page.locator("tbody tr[data-invoice]").evaluateAll((rows) => rows.map((r) => r.getAttribute("data-invoice")));
  expect((await numbers())[0]).toBe("INV-0014");
  await page.getByRole("link", { name: "Number" }).click();
  await page.waitForURL("**/invoices?sort=number&dir=asc");
  await ready(page);
  expect((await numbers())[0]).toBe("INV-0001");
  await page.getByRole("link", { name: "Overdue" }).click();
  await page.waitForURL(/status=overdue/);
  await ready(page);
  await expect(page.locator("tbody [data-status]").first()).toHaveAttribute("data-status", "overdue");
  await expect(page.locator('tbody [data-status]:not([data-status="overdue"])')).toHaveCount(0);
  await page.getByLabel("Search invoices").fill("kelp");
  await page.getByRole("button", { name: "Search" }).click();
  await page.waitForURL(/q=kelp/);
  await ready(page);
  expect(await numbers()).toEqual(["INV-0007"]);
});

test("creating an invoice validates input, then saves line items and totals", async ({ page }) => {
  await page.goto("/invoices/new");
  await ready(page);
  await page.getByLabel("Unit price").fill("");
  await page.getByRole("button", { name: "Create invoice" }).click();
  await expect(page.getByText("Choose a customer")).toBeVisible();
  await expect(page.getByText("Price must be a number from 0 to 100000")).toBeVisible();
  await ready(page);

  await page.getByRole("combobox", { name: "Customer" }).click();
  await page.getByRole("option", { name: "Brackish Labs" }).click();
  await page.getByLabel("Tax rate (%)").fill("10");
  await page.getByLabel("Description").fill("Microscope time");
  await page.getByLabel("Quantity").fill("2.5");
  await page.getByLabel("Unit price").fill("40");
  await page.getByRole("button", { name: "Add line" }).click();
  const second = page.getByRole("group", { name: "Line 2" });
  await second.getByLabel("Description").fill("Sample prep");
  await second.getByLabel("Quantity").fill("1");
  await second.getByLabel("Unit price").fill("15.55");
  await expect(page.locator('[data-total="total"]')).toHaveText("$127.11");
  await page.getByRole("button", { name: "Create invoice" }).click();
  await page.waitForURL(/\/invoices\/[^/]+\?created=1$/);
  await ready(page);
  await expect(page.getByRole("heading", { name: "INV-0015" })).toBeVisible();
  await expect(page.locator('[data-total="invoice"]')).toHaveText("$127.11");
  await expect(page.getByRole("cell", { name: "Microscope time" })).toBeVisible();
  await expect(page.getByRole("cell", { name: "Sample prep" })).toBeVisible();
});

test("a new customer appears in the list", async ({ page }) => {
  await page.goto("/customers");
  await ready(page);
  await page.getByRole("button", { name: "New customer" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Name").fill("Q");
  await dialog.getByRole("button", { name: "Add customer" }).click();
  await expect(dialog.getByText("Name must have at least 2 characters")).toBeVisible();
  await expect(dialog.getByText("Enter a valid email address")).toBeVisible();
  await dialog.getByLabel("Name").fill("Quillback Charters");
  await dialog.getByLabel("Billing email").fill("ops@quillback.test");
  await dialog.getByRole("button", { name: "Add customer" }).click();
  await expect(page.getByText("Customer Quillback Charters added")).toBeVisible();
  await expect(page.locator('tr[data-customer="Quillback Charters"]')).toBeVisible();
});
