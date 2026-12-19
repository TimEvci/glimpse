import { expect, login, MEMBER_STATE, ready, test } from "./fixtures";

test.describe("sign in", () => {
  test("a wrong password shows an error and keeps the email", async ({ page }) => {
    await login(page, "admin@quayside.test", "not-the-password");
    await expect(page.locator("[data-slot=alert]")).toHaveText("The email or password is not correct.");
    await expect(page.getByLabel("Email")).toHaveValue("admin@quayside.test");
  });

  test("an admin signs in, sees settings, and signs out", async ({ page }) => {
    await login(page, "admin@quayside.test");
    await page.waitForURL("**/dashboard");
    await ready(page);
    await expect(page.getByRole("link", { name: "Settings" })).toBeVisible();
    await page.getByRole("button", { name: "Sign out" }).click();
    await page.waitForURL("**/login");
    await page.goto("/invoices");
    await page.waitForURL("**/login");
  });

  test("a new sign-up starts a 14-day trial", async ({ page }) => {
    await page.goto("/signup");
    await ready(page);
    await page.getByLabel("Your name").fill("Nia New");
    await page.getByLabel("Team name").fill("Gullwing Ferries");
    await page.getByLabel("Email").fill("nia@gullwing.test");
    await page.getByLabel("Password").fill("short");
    await page.getByRole("button", { name: "Create account" }).click();
    await expect(page.getByText("Password must have at least 10 characters")).toBeVisible();
    await page.getByLabel("Password").fill("gullwing-pass-1");
    await page.getByRole("button", { name: "Create account" }).click();
    await page.waitForURL("**/dashboard");
    await ready(page);
    await expect(page.locator('[data-trial="active"]')).toContainText("Trial: 14 days left");
  });
});

test.describe("member role", () => {
  test.use({ storageState: MEMBER_STATE });

  test("a member does not see settings and is sent back from it", async ({ page }) => {
    await page.goto("/dashboard");
    await ready(page);
    await expect(page.getByRole("link", { name: "Invoices", exact: true })).toBeVisible();
    await expect(page.getByRole("link", { name: "Settings" })).toHaveCount(0);
    await page.goto("/settings");
    await page.waitForURL("**/dashboard?denied=settings");
    await expect(page.getByText("Only admins can open settings.")).toBeVisible();
  });
});
