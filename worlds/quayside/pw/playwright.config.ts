import { defineConfig, devices } from "@playwright/test";

export default defineConfig({
  testDir: "../app/e2e",
  outputDir: "/tmp/pw-results",
  fullyParallel: false,
  workers: 1,
  retries: 0,
  reporter: [["line"]],
  timeout: 30_000,
  expect: { timeout: 10_000 },
  use: {
    baseURL: process.env.APP_URL || "http://127.0.0.1:3100",
    trace: "off",
    ...devices["Desktop Chrome"],
    viewport: { width: 1280, height: 800 },
  },
  projects: [
    { name: "setup", testMatch: /auth\.setup\.ts/ },
    { name: "screenshots", testMatch: /screenshots\.spec\.ts/, dependencies: ["setup"] },
    { name: "e2e", testIgnore: /screenshots\.spec\.ts|auth\.setup\.ts/, dependencies: ["setup", "screenshots"] },
  ],
});
