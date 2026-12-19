import path from "node:path";
import { defineConfig } from "vitest/config";
import { OFFLINE_GUARD, profileConfig } from "./scripts/profiles";

const testTz = process.env.QUAYSIDE_TEST_TZ ?? "UTC";
const testEnv = { ...profileConfig("test").env, TZ: testTz };

export default defineConfig({
  resolve: { alias: { "@": path.resolve(import.meta.dirname, "src") } },
  test: {
    env: { TZ: testTz },
    execArgv: process.env.QUAYSIDE_ALLOW_NETWORK === "1" ? [] : ["--require", OFFLINE_GUARD],
    projects: [
      { extends: true, test: { name: "unit", include: ["tests/unit/**/*.test.ts"], environment: "node" } },
      {
        extends: true,
        test: { name: "property", include: ["tests/property/**/*.test.ts"], environment: "node", testTimeout: 30_000, setupFiles: ["tests/helpers/fast-check-seed.ts"] },
      },
      {
        extends: true,
        test: {
          name: "integration",
          include: ["tests/integration/**/*.test.ts"],
          environment: "node",
          env: testEnv,
          globalSetup: ["tests/helpers/integration-global-setup.ts"],
          fileParallelism: false,
          testTimeout: 30_000,
          hookTimeout: 60_000,
        },
      },
    ],
  },
});
