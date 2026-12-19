import { spawn, type ChildProcess } from "node:child_process";
import { startPostgres, wipePostgres } from "./pg";
import { profileConfig, ROOT, type ProfileName } from "./profiles";
import { argValue, bin, hasFlag, run } from "./run";

const profile = profileConfig(argValue("profile", "dev") as ProfileName);
const nextMode = argValue("next", "dev");
const children: { name: string; proc: ChildProcess }[] = [];
let shuttingDown = false;

function prefixed(name: string, proc: ChildProcess) {
  const write = (chunk: Buffer) => {
    for (const line of chunk.toString().split("\n")) if (line.trim()) process.stdout.write(`[${name}] ${line}\n`);
  };
  proc.stdout?.on("data", write);
  proc.stderr?.on("data", write);
}

function start(name: string, cmd: string, args: string[]) {
  const proc = spawn(cmd, args, { cwd: ROOT, env: { ...process.env, ...profile.env }, stdio: ["ignore", "pipe", "pipe"] });
  prefixed(name, proc);
  proc.once("exit", (code, signal) => {
    if (!shuttingDown) {
      console.error(`[stack] ${name} exited (${code ?? signal}); stopping`);
      void shutdown(1);
    }
  });
  children.push({ name, proc });
}

let stopPg: () => Promise<void> = async () => {};

async function shutdown(code: number) {
  if (shuttingDown) return;
  shuttingDown = true;
  await Promise.all(
    children.map(
      ({ proc }) =>
        new Promise<void>((resolve) => {
          if (proc.exitCode !== null || proc.signalCode !== null) return resolve();
          const t = setTimeout(() => proc.kill("SIGKILL"), 5_000);
          proc.once("exit", () => {
            clearTimeout(t);
            resolve();
          });
          proc.kill("SIGTERM");
        }),
    ),
  );
  await stopPg().catch(() => {});
  process.exit(code);
}

async function main() {
  process.on("SIGINT", () => void shutdown(0));
  process.on("SIGTERM", () => void shutdown(0));
  if (hasFlag("fresh")) await wipePostgres(profile.pgDir);
  const pg = await startPostgres({ dir: profile.pgDir, port: profile.pgPort, quiet: true });
  stopPg = pg.stop;
  console.log(`[stack] postgres ${pg.url}${pg.startedHere ? "" : " (already running)"}`);
  await run(bin("prisma"), ["migrate", "deploy"], profile.env);
  if (hasFlag("seed")) await run(bin("tsx"), ["prisma/seed.ts"], profile.env);
  start("fakepay", bin("tsx"), ["services/fakepay/main.ts"]);
  start("mail", bin("tsx"), ["services/mailcatcher/main.ts"]);
  start("worker", bin("tsx"), ["src/worker/main.ts"]);
  if (nextMode === "dev") start("next", bin("next"), ["dev", "-p", String(profile.appPort), "-H", "127.0.0.1"]);
  else if (nextMode === "start") start("next", bin("next"), ["start", "-p", String(profile.appPort), "-H", "127.0.0.1"]);
  console.log(`[stack] app ${profile.env.APP_URL}  fakepay ${profile.env.FAKEPAY_API_URL}  mail ${profile.env.MAIL_API_URL}`);
}

main().catch((e) => {
  console.error(e);
  void shutdown(1);
});
