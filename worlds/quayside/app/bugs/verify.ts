import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { BUG_NAMES, type BugName } from "../src/lib/bugs";
import { argValue, hasFlag } from "../scripts/run";
import { CATALOG, type Catcher } from "./catalog";

const ROOT = path.resolve(import.meta.dirname, "..");
const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

function command(c: Catcher): string[] {
  if (c.tier === "e2e") return ["node_modules/.bin/playwright", "test", c.file, "e2e/auth.setup.ts", "--project", "setup", "--project", "e2e", "--no-deps", "-g", `sign in as|${escape(c.test)}`];
  return ["node_modules/.bin/vitest", "run", "--project", c.tier, c.file, "-t", escape(c.test)];
}

function runCatcher(c: Catcher, bug: string): { ok: boolean; seconds: number } {
  const [cmd, ...args] = command(c);
  const start = performance.now();
  const r = spawnSync(cmd, args, {
    cwd: ROOT,
    env: { ...process.env, QUAYSIDE_BUGS: bug, PLAYWRIGHT_BROWSERS_PATH: path.join(ROOT, ".playwright-browsers") },
    encoding: "utf8",
  });
  return { ok: r.status === 0, seconds: (performance.now() - start) / 1000 };
}

const only = argValue("only", "");
const bugs = (only ? only.split(",") : [...BUG_NAMES]) as BugName[];
const needsBuild = bugs.some((b) => CATALOG[b].catchers.some((c) => c.tier === "e2e"));
if (needsBuild && !hasFlag("no-build")) {
  const b = spawnSync("node_modules/.bin/next", ["build"], { cwd: ROOT, stdio: "inherit", env: { ...process.env, NEXT_TELEMETRY_DISABLED: "1" } });
  if (b.status !== 0) process.exit(1);
}

const rows: string[] = [];
let failures = 0;
for (const bug of bugs) {
  for (const c of CATALOG[bug].catchers) {
    const clean = runCatcher(c, "");
    const planted = runCatcher(c, bug);
    const caught = clean.ok && !planted.ok;
    if (!caught) failures++;
    const verdict = caught ? "caught" : !clean.ok ? "FAILS WITHOUT BUG" : "MISSED";
    console.log(`${verdict.padEnd(18)} ${bug.padEnd(20)} ${c.tier.padEnd(12)} ${c.test}`);
    rows.push(`| \`${bug}\` | ${c.tier} | \`${c.file}\` › ${c.test} | ${verdict} |`);
  }
}

if (!only) {
  const table = [
    "| Bug | Tier | Catching test | Result |",
    "| --- | --- | --- | --- |",
    ...rows,
  ].join("\n");
  fs.writeFileSync(path.join(ROOT, "bugs", "RESULTS.md"), `# Planted bug results\n\nWritten by \`pnpm bugs:verify\`. Each row ran the test with no bug (must pass) and with the bug (must fail).\n\n${table}\n`);
}
if (failures) {
  console.error(`${failures} catcher(s) did not catch their bug`);
  process.exit(1);
}
console.log("every planted bug is caught");
