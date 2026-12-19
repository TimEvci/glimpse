import fs from "node:fs";
import { ADMIN_STATE, MEMBER_STATE, expect, login, ready, test } from "./fixtures";

for (const [email, file] of [
  ["admin@quayside.test", ADMIN_STATE],
  ["member@quayside.test", MEMBER_STATE],
] as const) {
  test(`sign in as ${email}`, async ({ page }) => {
    fs.mkdirSync(".data/e2e-auth", { recursive: true });
    await login(page, email);
    await page.waitForURL("**/dashboard");
    await ready(page);
    await expect(page.getByRole("heading", { name: "Dashboard" })).toBeVisible();
    await page.context().storageState({ path: file });
  });
}
