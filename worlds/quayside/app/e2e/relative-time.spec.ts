import { ADMIN_STATE, expect, ready, SEED_EPOCH, test } from "./fixtures";

test.use({ storageState: ADMIN_STATE });

test("'x minutes ago' labels stay fresh after client-side navigation", async ({ page }) => {
  await page.clock.install({ time: SEED_EPOCH });
  await page.goto("/dashboard");
  await ready(page);
  const item = page.getByTestId("activity").getByRole("listitem").filter({ hasText: "Invoice INV-0014 created" });
  await expect(item.locator("time")).toHaveText("5 minutes ago");
  await page.clock.fastForward("02:00:00");
  await expect(item.locator("time")).toHaveText("2 hours ago");
  await item.getByRole("link").click();
  await page.waitForURL("**/invoices/inv_0014");
  await ready(page);
  await expect(page.getByText(/^Created/).locator("time")).toHaveText("2 hours ago");
});
