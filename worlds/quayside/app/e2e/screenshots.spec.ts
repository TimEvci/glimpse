import { ADMIN_STATE, expect, ready, test } from "./fixtures";

test.use({ storageState: ADMIN_STATE });

const PAGES = [
  { name: "dashboard", path: "/dashboard" },
  { name: "invoices", path: "/invoices" },
  { name: "invoice-detail", path: "/invoices/inv_0003" },
];
const VIEWPORTS = [
  { name: "desktop", width: 1280, height: 800 },
  { name: "phone", width: 390, height: 844 },
];
const SCHEMES = ["light", "dark"] as const;

for (const p of PAGES)
  for (const v of VIEWPORTS)
    for (const scheme of SCHEMES)
      test(`${p.name} ${v.name} ${scheme}`, async ({ page }) => {
        await page.setViewportSize({ width: v.width, height: v.height });
        await page.emulateMedia({ colorScheme: scheme, reducedMotion: "reduce" });
        await page.goto(p.path);
        await ready(page);
        await expect(page.locator("html")).toHaveClass(new RegExp(`\\b${scheme}\\b`));
        const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
        expect(overflow, "page scrolls sideways").toBeLessThanOrEqual(0);
        await page.screenshot({ path: `artifacts/screenshots/${p.name}-${v.name}-${scheme}.png`, fullPage: true, animations: "disabled" });
      });
