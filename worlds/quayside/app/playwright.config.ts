import { defineConfig, devices } from "@playwright/test";
import { profileConfig } from "./scripts/profiles";

const e2e = profileConfig("e2e");

export default defineConfig({
  testDir: "e2e",
  outputDir: "test-results",
  fullyParallel: false,
  workers: 1,
  retries: 0,
  reporter: [["list"]],
  timeout: 30_000,
  expect: { timeout: 10_000 },
  use: {
    baseURL: e2e.env.APP_URL,
    trace: "retain-on-failure",
    ...devices["Desktop Chrome"],
    viewport: { width: 1280, height: 800 },
  },
  projects: [
    { name: "setup", testMatch: /auth\.setup\.ts/ },
    { name: "screenshots", testMatch: /screenshots\.spec\.ts/, dependencies: ["setup"] },
    { name: "e2e", testIgnore: /screenshots\.spec\.ts|auth\.setup\.ts/, dependencies: ["setup", "screenshots"] },
  ],
  webServer: {
    command: "node_modules/.bin/tsx scripts/stack.ts --profile e2e --next start --seed",
    url: `${e2e.env.APP_URL}/api/health`,
    reuseExistingServer: false,
    timeout: 120_000,
    stdout: process.env.E2E_SERVER_LOGS ? "pipe" : "ignore",
    stderr: "pipe",
    gracefulShutdown: { signal: "SIGTERM", timeout: 10_000 },
  },
});
