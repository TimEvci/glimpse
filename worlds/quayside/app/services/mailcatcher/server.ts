import http from "node:http";
import type { AddressInfo } from "node:net";
import { simpleParser } from "mailparser";
import { SMTPServer } from "smtp-server";

export type CaughtMessage = { id: number; from: string; to: string[]; subject: string; text: string; receivedAt: string };

export async function startMailcatcher(opts: { smtpPort?: number; httpPort?: number; log?: (l: string) => void } = {}) {
  const messages: CaughtMessage[] = [];
  let seq = 0;
  const log = opts.log ?? (() => {});
  const smtp = new SMTPServer({
    authOptional: true,
    disabledCommands: ["STARTTLS", "AUTH"],
    logger: false,
    onData(stream, session, callback) {
      simpleParser(stream)
        .then((parsed) => {
          seq += 1;
          const msg: CaughtMessage = {
            id: seq,
            from: session.envelope.mailFrom ? session.envelope.mailFrom.address : "",
            to: session.envelope.rcptTo.map((r) => r.address),
            subject: parsed.subject ?? "",
            text: (parsed.text ?? "").trim(),
            receivedAt: new Date().toISOString(),
          };
          messages.push(msg);
          log(`mail #${msg.id} to ${msg.to.join(",")}: ${msg.subject}`);
          callback();
        })
        .catch((e) => callback(e));
    },
  });
  await new Promise<void>((resolve, reject) => {
    smtp.once("error", reject);
    smtp.listen(opts.smtpPort ?? 0, "127.0.0.1", () => resolve());
  });
  const smtpPort = (smtp.server.address() as AddressInfo).port;

  const api = http.createServer((req, res) => {
    const url = new URL(req.url ?? "/", "http://mail.local");
    const json = (status: number, body: unknown) => {
      res.writeHead(status, { "content-type": "application/json" });
      res.end(JSON.stringify(body));
    };
    if (url.pathname === "/health") return json(200, { ok: true, offlineGuard: (globalThis as { __quaysideOfflineGuard?: boolean }).__quaysideOfflineGuard === true });
    if (url.pathname === "/api/messages" && req.method === "GET") {
      const to = url.searchParams.get("to");
      return json(200, { data: to ? messages.filter((m) => m.to.includes(to)) : messages });
    }
    if (url.pathname === "/api/messages" && req.method === "DELETE") {
      messages.length = 0;
      return json(200, { ok: true });
    }
    const m = /^\/api\/messages\/(\d+)$/.exec(url.pathname);
    if (m && req.method === "GET") {
      const msg = messages.find((x) => x.id === Number(m[1]));
      return msg ? json(200, msg) : json(404, { error: "not found" });
    }
    return json(404, { error: "not found" });
  });
  await new Promise<void>((resolve) => api.listen(opts.httpPort ?? 0, "127.0.0.1", resolve));
  const httpPort = (api.address() as AddressInfo).port;

  return {
    smtpPort,
    httpPort,
    apiUrl: `http://127.0.0.1:${httpPort}`,
    messages,
    async close() {
      api.closeAllConnections();
      await new Promise<void>((r) => api.close(() => r()));
      await new Promise<void>((r) => smtp.close(() => r()));
    },
  };
}
