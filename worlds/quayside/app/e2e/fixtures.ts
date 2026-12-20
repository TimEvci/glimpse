import { test as base, expect, type Page } from "@playwright/test";
import { profileConfig } from "../scripts/profiles";

const env = profileConfig("e2e").env;

export const FAKEPAY_URL = env.FAKEPAY_API_URL;
export const FAKEPAY_KEY = env.FAKEPAY_API_KEY;
export const MAIL_URL = env.MAIL_API_URL;
export const SEED_EPOCH = new Date("2026-12-01T09:00:00.000Z");
export const PASSWORD = "quayside-pass-1";
export const ADMIN_STATE = ".data/e2e-auth/admin.json";
export const MEMBER_STATE = ".data/e2e-auth/member.json";

const LOCAL_HOSTS = new Set(["127.0.0.1", "localhost"]);

export const test = base.extend<{ networkGuard: string[] }>({
  ...(process.env.GLIMPSE_CDP_URL
    ? {
        browser: [
          async ({ playwright }, use) => {
            const browser = await playwright.chromium.connectOverCDP(process.env.GLIMPSE_CDP_URL!);
            await use(browser);
            await browser.close();
          },
          { scope: "worker" as const },
        ],
      }
    : {}),
  networkGuard: [
    async ({ context }, use) => {
      const blocked: string[] = [];
      await context.route(
        (url) => !LOCAL_HOSTS.has(url.hostname) && url.protocol !== "data:" && url.protocol !== "blob:",
        (route) => {
          blocked.push(route.request().url());
          return route.abort("blockedbyclient");
        },
      );
      await use(blocked);
      expect(blocked, "requests left the machine").toEqual([]);
    },
    { auto: true },
  ],
});

export { expect };

export async function ready(page: Page) {
  await expect(page.locator("html")).toHaveAttribute("data-ready", "true");
}

export async function live(page: Page) {
  await expect(page.locator("html")).toHaveAttribute("data-live", "ready");
}

export async function login(page: Page, email: string, password = PASSWORD) {
  await page.goto("/login");
  await ready(page);
  await page.getByLabel("Email").fill(email);
  await page.getByLabel("Password").fill(password);
  await page.getByRole("button", { name: "Sign in" }).click();
}

export async function charges(reference: string): Promise<{ id: string; status: string }[]> {
  const res = await fetch(`${FAKEPAY_URL}/v1/charges?reference=${reference}`, { headers: { authorization: `Bearer ${FAKEPAY_KEY}` } });
  return (await res.json()).data;
}

export async function mailTo(address: string): Promise<{ subject: string; text: string }[]> {
  const res = await fetch(`${MAIL_URL}/api/messages?to=${encodeURIComponent(address)}`);
  return (await res.json()).data;
}
