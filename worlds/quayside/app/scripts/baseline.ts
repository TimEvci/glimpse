import { execSync, spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { profileConfig, ROOT } from "./profiles";
import { argValue } from "./run";

const RUNS = Number(argValue("runs", "3"));
const BROWSERS = path.join(ROOT, ".playwright-browsers");
const env = { ...process.env, PLAYWRIGHT_BROWSERS_PATH: BROWSERS, NEXT_TELEMETRY_DISABLED: "1", QUAYSIDE_BUGS: "" };

type Row = { item: string; command: string; samples: number[]; note?: string };
const rows: Row[] = [];

function timed(cmd: string, args: string[], extraEnv: Record<string, string> = {}): number {
  const start = performance.now();
  const r = spawnSync(cmd, args, { cwd: ROOT, env: { ...env, ...extraEnv }, stdio: ["ignore", "ignore", "pipe"], encoding: "utf8" });
  const s = (performance.now() - start) / 1000;
  if (r.status !== 0) throw new Error(`${cmd} ${args.join(" ")} failed:\n${r.stderr}`);
  return s;
}

function measure(item: string, command: string, fn: () => number, note?: string) {
  const samples: number[] = [];
  for (let i = 0; i < RUNS; i++) {
    const s = fn();
    samples.push(s);
    console.log(`${item} run ${i + 1}: ${s.toFixed(2)} s`);
  }
  rows.push({ item, command, samples, note });
}

async function devStart(): Promise<number> {
  const dev = profileConfig("dev");
  const start = performance.now();
  const child = spawn("pnpm", ["dev"], { cwd: ROOT, env, stdio: "ignore", detached: true });
  try {
    for (;;) {
      try {
        const res = await fetch(`${dev.env.APP_URL}/login`);
        if (res.status === 200) {
          await res.text();
          break;
        }
      } catch {}
      if (performance.now() - start > 120_000) throw new Error("dev server did not start");
      await new Promise((r) => setTimeout(r, 50));
    }
    return (performance.now() - start) / 1000;
  } finally {
    const exited = new Promise((r) => child.once("exit", r));
    process.kill(-child.pid!, "SIGTERM");
    await exited;
    await new Promise((r) => setTimeout(r, 1500));
  }
}

function screenshotTests(): { wall: number; tests: number } {
  const out = path.join(ROOT, "test-results", "baseline-screenshots.json");
  const start = performance.now();
  const r = spawnSync("pnpm", ["e2e:run", "--project", "screenshots", "--reporter=json"], {
    cwd: ROOT,
    env: { ...env, PLAYWRIGHT_JSON_OUTPUT_NAME: out },
    stdio: ["ignore", "ignore", "pipe"],
    encoding: "utf8",
  });
  const wall = (performance.now() - start) / 1000;
  if (r.status !== 0) throw new Error(`screenshots failed:\n${r.stderr}`);
  const report = JSON.parse(fs.readFileSync(out, "utf8"));
  let ms = 0;
  let count = 0;
  const walk = (suite: { specs?: { file: string; tests: { results: { duration: number }[] }[] }[]; suites?: unknown[] }) => {
    for (const spec of suite.specs ?? [])
      if (spec.file.includes("screenshots"))
        for (const t of spec.tests)
          for (const res of t.results) {
            ms += res.duration;
            count++;
          }
    for (const s of (suite.suites ?? []) as (typeof suite)[]) walk(s);
  };
  for (const s of report.suites) walk(s);
  if (count !== 12) throw new Error(`expected 12 screenshot tests, saw ${count}`);
  return { wall, tests: ms / 1000 };
}

const CHANGE_FILE = path.join(ROOT, "src", "components", "app", "page-header.tsx");

async function main() {
  const original = fs.readFileSync(CHANGE_FILE, "utf8");
  try {
    for (const cold of [true, false]) {
      const samples: number[] = [];
      for (let i = 0; i < RUNS; i++) {
        if (cold) fs.rmSync(path.join(ROOT, ".next"), { recursive: true, force: true });
        const s = await devStart();
        samples.push(s);
        console.log(`dev start ${cold ? "cold" : "warm"} run ${i + 1}: ${s.toFixed(2)} s`);
      }
      rows.push({
        item: `Dev server start, ${cold ? "cold (\`.next\` removed)" : "warm (dev cache kept)"}: stack up and first \`/login\` 200`,
        command: "pnpm dev",
        samples,
        note: cold ? "Starts Postgres, fakepay, the mail catcher, the worker and `next dev`; the time includes the first compile of `/login`." : undefined,
      });
    }

    measure("Production build, cold (`.next` removed)", "rm -rf .next && pnpm build", () => {
      fs.rmSync(path.join(ROOT, ".next"), { recursive: true, force: true });
      return timed("pnpm", ["build"]);
    });

    let flip = false;
    measure("Production build after a one-line change", "edit one line, then pnpm build", () => {
      flip = !flip;
      fs.writeFileSync(CHANGE_FILE, original.replace('<h1 className="text-2xl', flip ? '<h1 data-edit="1" className="text-2xl' : '<h1 data-edit="2" className="text-2xl'));
      return timed("pnpm", ["build"]);
    }, "Each run changes the same line in `src/components/app/page-header.tsx` after a previous build.");
    fs.writeFileSync(CHANGE_FILE, original);
    timed("pnpm", ["build"]);

    measure("Lint", "pnpm lint", () => timed("pnpm", ["lint"]));
    measure("Typecheck", "pnpm typecheck", () => timed("pnpm", ["typecheck"]));
    measure("Unit tests", "pnpm test:unit", () => timed("pnpm", ["test:unit"]));
    measure("Property tests", "pnpm test:prop", () => timed("pnpm", ["test:prop"]));
    measure("Integration tests (starts its own Postgres)", "pnpm test:int", () => timed("pnpm", ["test:int"]));
    measure("Check command", "pnpm check", () => timed("pnpm", ["check"]));
    measure("E2E suite (stack start, 28 tests incl. 12 screenshots)", "pnpm e2e:run", () => timed("pnpm", ["e2e:run"]), "Needs a production build; build time is in the rows above.");

    const shots = { wall: [] as number[], tests: [] as number[] };
    for (let i = 0; i < RUNS; i++) {
      const s = screenshotTests();
      shots.wall.push(s.wall);
      shots.tests.push(s.tests);
      console.log(`screenshots run ${i + 1}: wall ${s.wall.toFixed(2)} s, tests ${s.tests.toFixed(2)} s`);
    }
    rows.push({ item: "12 screenshots, whole command (stack start, sign-in, 12 tests)", command: "pnpm e2e:run --project screenshots", samples: shots.wall });
    rows.push({ item: "12 screenshots, the 12 tests only (sum of test durations)", command: "same run, from the JSON reporter", samples: shots.tests });
  } finally {
    fs.writeFileSync(CHANGE_FILE, original);
  }

  const cpu = execSync("sysctl -n machdep.cpu.brand_string").toString().trim();
  const fmt = (n: number) => n.toFixed(2);
  const table = [
    "| Item | Command | Min (s) | Max (s) | Runs (s) |",
    "| --- | --- | ---: | ---: | --- |",
    ...rows.map((r) => `| ${r.item} | \`${r.command}\` | ${fmt(Math.min(...r.samples))} | ${fmt(Math.max(...r.samples))} | ${r.samples.map(fmt).join(", ")} |`),
  ].join("\n");
  const notes = rows.filter((r) => r.note).map((r) => `- ${r.item}: ${r.note}`).join("\n");
  const doc = `# Baseline timings

Measured by \`pnpm baseline\` (\`scripts/baseline.ts\`) on ${new Date().toISOString().slice(0, 10)}. Each item ran ${RUNS} times, one after another. Nothing else from this repo ran at the same time. A cold \`pnpm install\` is not included.

Host: ${cpu}, ${os.cpus().length} cores, ${Math.round(os.totalmem() / 2 ** 30)} GB RAM, macOS ${os.release()} (Darwin), Node ${process.version}.

${table}

Notes:

${notes}
- Wall-clock time with \`performance.now()\` around each child process.
- E2E and screenshot rows include starting embedded Postgres, migrating, seeding, and starting fakepay, the mail catcher, the worker and \`next start\`.
`;
  fs.mkdirSync(path.join(ROOT, "docs"), { recursive: true });
  fs.writeFileSync(path.join(ROOT, "docs", "baseline.md"), doc);
  console.log(doc);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
