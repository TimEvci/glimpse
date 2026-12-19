import http from "node:http";
import type { AddressInfo } from "node:net";
import { signPayload } from "../../src/lib/signature";
import { createChargeStore, type Charge } from "./core";

export type FakepayOptions = {
  port?: number;
  apiKey: string;
  webhookSecret: string;
  webhookUrl: string;
  webhookDelayMs?: number;
  webhookRetries?: number;
  now?: () => number;
  log?: (line: string) => void;
};

function readBody(req: http.IncomingMessage): Promise<string> {
  return new Promise((resolve, reject) => {
    const chunks: Buffer[] = [];
    req.on("data", (c: Buffer) => chunks.push(c));
    req.on("end", () => resolve(Buffer.concat(chunks).toString("utf8")));
    req.on("error", reject);
  });
}

function send(res: http.ServerResponse, status: number, body: unknown, headers: Record<string, string> = {}) {
  res.writeHead(status, { "content-type": "application/json", ...headers });
  res.end(JSON.stringify(body));
}

export async function startFakepay(opts: FakepayOptions) {
  const now = opts.now ?? (() => Date.now());
  const store = createChargeStore(now);
  const log = opts.log ?? (() => {});
  const pending = new Set<NodeJS.Timeout>();
  let inflight = 0;
  const deliveries: { eventId: string; attempt: number; status: number | string }[] = [];

  function schedule(fn: () => void, ms: number) {
    const t = setTimeout(() => {
      pending.delete(t);
      fn();
    }, ms);
    pending.add(t);
  }

  function deliver(charge: Charge, attempt = 1) {
    const event = {
      id: `evt_${charge.id}`,
      type: charge.status === "succeeded" ? "charge.succeeded" : "charge.failed",
      created: Math.floor(now() / 1000),
      data: { object: charge },
    };
    const body = JSON.stringify(event);
    const signature = signPayload(opts.webhookSecret, Math.floor(now() / 1000), body);
    inflight += 1;
    fetch(opts.webhookUrl, { method: "POST", headers: { "content-type": "application/json", "fakepay-signature": signature }, body })
      .finally(() => {
        inflight -= 1;
      })
      .then((r) => {
        deliveries.push({ eventId: event.id, attempt, status: r.status });
        log(`webhook ${event.id} attempt ${attempt} -> ${r.status}`);
        if (!r.ok && attempt < (opts.webhookRetries ?? 3)) schedule(() => deliver(charge, attempt + 1), 1000 * 2 ** (attempt - 1));
      })
      .catch((e) => {
        deliveries.push({ eventId: event.id, attempt, status: String(e?.cause?.code ?? e) });
        log(`webhook ${event.id} attempt ${attempt} failed: ${e}`);
        if (attempt < (opts.webhookRetries ?? 3)) schedule(() => deliver(charge, attempt + 1), 1000 * 2 ** (attempt - 1));
      });
  }

  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url ?? "/", "http://fakepay.local");
    try {
      if (req.method === "GET" && url.pathname === "/health")
        return send(res, 200, { ok: true, offlineGuard: (globalThis as { __quaysideOfflineGuard?: boolean }).__quaysideOfflineGuard === true });
      if (req.method === "POST" && url.pathname === "/__reset") {
        store.reset();
        deliveries.length = 0;
        return send(res, 200, { ok: true });
      }
      if (req.method === "GET" && url.pathname === "/__deliveries") return send(res, 200, { data: deliveries });
      if (req.headers.authorization !== `Bearer ${opts.apiKey}`) return send(res, 401, { error: "invalid api key" });
      if (req.method === "GET" && url.pathname === "/v1/charges") {
        return send(res, 200, { data: store.list(url.searchParams.get("reference") ?? undefined) });
      }
      if (req.method === "POST" && url.pathname === "/v1/charges") {
        const raw = await readBody(req);
        let body: unknown;
        try {
          body = JSON.parse(raw);
        } catch {
          return send(res, 400, { error: "invalid json" });
        }
        const key = String(req.headers["idempotency-key"] ?? "");
        const result = store.create(key, body);
        if (result.kind === "invalid") return send(res, 400, { error: result.message });
        if (result.kind === "conflict") return send(res, 409, { error: result.message });
        if (result.kind === "created") {
          log(`charge ${result.charge.id} ${result.charge.status} ${result.charge.amount} ${result.charge.currency} key=${key}`);
          schedule(() => deliver(result.charge), opts.webhookDelayMs ?? 250);
          return send(res, 200, result.charge);
        }
        return send(res, 200, result.charge, { "idempotent-replayed": "true" });
      }
      return send(res, 404, { error: "not found" });
    } catch (e) {
      return send(res, 500, { error: String(e) });
    }
  });

  await new Promise<void>((resolve) => server.listen(opts.port ?? 0, "127.0.0.1", resolve));
  const port = (server.address() as AddressInfo).port;
  return {
    port,
    url: `http://127.0.0.1:${port}`,
    store,
    deliveries,
    async drain() {
      while (pending.size > 0 || inflight > 0) await new Promise((r) => setTimeout(r, 10));
    },
    async close() {
      for (const t of pending) clearTimeout(t);
      pending.clear();
      server.closeAllConnections();
      await new Promise<void>((resolve) => server.close(() => resolve()));
    },
  };
}
