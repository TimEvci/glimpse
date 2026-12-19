import fs from "node:fs";
import path from "node:path";
import { ROOT } from "./profiles";

const DIRS = ["src", "services", "scripts", "prisma", "e2e", "tests"];
const SKIP = [path.join("src", "generated")];
const EXT = new Set([".ts", ".tsx", ".css", ".mjs", ".js"]);
const URL_RE = /\bhttps?:\/\/(?!127\.0\.0\.1|localhost|fakepay\.local|mail\.local)([a-z0-9.-]+)/gi;
const ALLOWED_HOSTS = new Set(["www.w3.org", "192.0.2.1", "example.test"]);

const problems: string[] = [];

function walk(dir: string) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    const rel = path.relative(ROOT, full);
    if (SKIP.some((s) => rel.startsWith(s))) continue;
    if (entry.isDirectory()) walk(full);
    else if (EXT.has(path.extname(entry.name)) && rel !== path.join("scripts", "check-offline.ts")) {
      const text = fs.readFileSync(full, "utf8");
      if (text.includes("next/font/google")) problems.push(`${rel}: uses next/font/google`);
      for (const m of text.matchAll(URL_RE)) if (!ALLOWED_HOSTS.has(m[1].toLowerCase())) problems.push(`${rel}: external URL ${m[0]}`);
    }
  }
}

for (const d of DIRS) if (fs.existsSync(path.join(ROOT, d))) walk(path.join(ROOT, d));

if (problems.length) {
  console.error(`Offline check failed:\n${problems.join("\n")}`);
  process.exit(1);
}
console.log("offline check: no external URLs or remote fonts");
