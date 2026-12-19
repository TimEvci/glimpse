import sharp from "sharp";
import { ADMIN_STATE, expect, ready, test } from "./fixtures";

test.use({ storageState: ADMIN_STATE });

test("an admin uploads a logo; it is resized and shows in the sidebar", async ({ page }) => {
  await page.goto("/settings");
  await ready(page);
  await page.getByLabel("Team logo").setInputFiles({ name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("not an image") });
  await page.getByRole("button", { name: "Upload logo" }).click();
  await expect(page.getByText("The file is not a readable image")).toBeVisible();

  const png = await sharp({ create: { width: 1200, height: 600, channels: 3, background: "#0f766e" } }).png().toBuffer();
  await page.getByLabel("Team logo").setInputFiles({ name: "logo.png", mimeType: "image/png", buffer: png });
  await page.getByRole("button", { name: "Upload logo" }).click();
  await expect(page.getByText("Logo saved (256×128).")).toBeVisible();
  await ready(page);
  const current = page.getByRole("img", { name: "Current team logo" });
  await expect(current).toBeVisible();
  expect(await current.evaluate((img: HTMLImageElement) => [img.complete, img.naturalWidth, img.naturalHeight])).toEqual([true, 256, 128]);
  const sidebarLogo = page.locator('[data-sidebar="header"] img');
  await expect(sidebarLogo).toBeVisible();
  await expect.poll(() => sidebarLogo.evaluate((img: HTMLImageElement) => img.complete && img.naturalWidth)).toBe(256);
});
