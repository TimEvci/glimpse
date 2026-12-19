import { defineConfig, globalIgnores } from "eslint/config";
import nextVitals from "eslint-config-next/core-web-vitals";
import nextTs from "eslint-config-next/typescript";

const eslintConfig = defineConfig([
  ...nextVitals,
  ...nextTs,
  {
    rules: {
      "no-restricted-imports": [
        "error",
        {
          paths: [
            { name: "embedded-postgres", message: "Import it only in scripts/pg-server.ts: its exit hook rewrites the exit code of the process that loads it." },
            { name: "next/font/google", message: "Fonts must be local: the app runs with no network." },
          ],
        },
      ],
    },
  },
  { files: ["scripts/pg-server.ts"], rules: { "no-restricted-imports": "off" } },
  { files: ["**/*.cjs"], rules: { "@typescript-eslint/no-require-imports": "off" } },
  globalIgnores([
    ".next/**",
    ".sandbox/**",
    "out/**",
    "build/**",
    "next-env.d.ts",
    "src/generated/**",
    ".data/**",
    ".playwright-browsers/**",
    "test-results/**",
    "playwright-report/**",
    "artifacts/**",
  ]),
]);

export default eslintConfig;
