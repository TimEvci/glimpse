import { spawn } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import path from "node:path";

export type RunningPostgres = { url: string; stop: () => Promise<void>; startedHere: boolean };

export function portOpen(port: number, host = "127.0.0.1"): Promise<boolean> {
  return new Promise((resolve) => {
    const socket = net.connect({ port, host });
    socket.once("connect", () => {
      socket.destroy();
      resolve(true);
    });
    socket.once("error", () => resolve(false));
  });
}

export async function startPostgres(opts: { dir: string; port: number; quiet?: boolean }): Promise<RunningPostgres> {
  const url = `postgresql://quayside:quayside@127.0.0.1:${opts.port}/quayside`;
  if (await portOpen(opts.port)) return { url, stop: async () => {}, startedHere: false };
  const child = spawn(process.execPath, [path.join(import.meta.dirname, "pg-server.ts"), opts.dir, String(opts.port)], {
    stdio: ["pipe", "pipe", opts.quiet ? "pipe" : "inherit"],
  });
  let stderr = "";
  child.stderr?.on("data", (d: Buffer) => (stderr += d.toString()));
  await new Promise<void>((resolve, reject) => {
    let out = "";
    child.stdout!.on("data", (d: Buffer) => {
      out += d.toString();
      if (out.includes("READY")) resolve();
    });
    child.once("exit", (code) => reject(new Error(`postgres exited with code ${code}: ${stderr.trim()}`)));
  });
  const exited = new Promise<void>((resolve) => child.once("exit", () => resolve()));
  return {
    url,
    startedHere: true,
    stop: async () => {
      if (child.exitCode === null) child.kill("SIGTERM");
      await exited;
    },
  };
}

export async function wipePostgres(dir: string) {
  fs.rmSync(dir, { recursive: true, force: true });
}
