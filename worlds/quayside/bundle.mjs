import { createRequire } from "node:module";
import path from "node:path";

const [app, out] = process.argv.slice(2).map((p) => path.resolve(p));
const fromApp = createRequire(path.join(app, "package.json"));
const esbuild = createRequire(fromApp.resolve("tsx/package.json"))("esbuild");
await esbuild.build({
  absWorkingDir: app,
  entryPoints: {
    fakepay: "services/fakepay/main.ts",
    mail: "services/mailcatcher/main.ts",
    worker: "src/worker/main.ts",
    seed: "prisma/seed.ts",
  },
  outdir: out,
  outExtension: { ".js": ".mjs" },
  bundle: true,
  platform: "node",
  format: "esm",
  target: "node24",
  alias: { "@": path.join(app, "src") },
  external: ["pg-native", "sharp"],
  banner: { js: "import { createRequire as __cr } from 'node:module'; const require = __cr(import.meta.url);" },
  logLevel: "warning",
});
