import pg from "pg";
import { env } from "@/lib/env";
import type { Db } from "./db";

export const EVENTS_CHANNEL = "quayside_events";

export type AppEvent = { type: "invoice.paid" | "invoice.payment_failed"; teamId: string; invoiceId: string; number: string; at: string };

export async function publishEvent(db: Db, event: AppEvent) {
  await db.$executeRaw`SELECT pg_notify(${EVENTS_CHANNEL}, ${JSON.stringify(event)})`;
}

type Listener = (event: AppEvent) => void;

type Hub = { listeners: Set<Listener>; client: pg.Client | null; connecting: Promise<void> | null };

const g = globalThis as unknown as { quaysideEventHub?: Hub };
const hub: Hub = g.quaysideEventHub ?? { listeners: new Set(), client: null, connecting: null };
g.quaysideEventHub = hub;

async function connect(url: string) {
  const client = new pg.Client({ connectionString: url });
  client.on("notification", (msg) => {
    if (msg.channel !== EVENTS_CHANNEL || !msg.payload) return;
    let event: AppEvent;
    try {
      event = JSON.parse(msg.payload);
    } catch {
      return;
    }
    for (const l of hub.listeners) l(event);
  });
  client.on("error", () => {
    hub.client = null;
    hub.connecting = null;
  });
  client.on("end", () => {
    hub.client = null;
    hub.connecting = null;
  });
  await client.connect();
  await client.query(`LISTEN ${EVENTS_CHANNEL}`);
  hub.client = client;
}

export async function subscribe(listener: Listener, url = env.databaseUrl): Promise<() => void> {
  hub.listeners.add(listener);
  if (!hub.client) {
    hub.connecting ??= connect(url).catch((e) => {
      hub.connecting = null;
      throw e;
    });
    await hub.connecting;
  }
  return () => {
    hub.listeners.delete(listener);
  };
}

export async function closeEventHub() {
  hub.listeners.clear();
  const c = hub.client;
  hub.client = null;
  hub.connecting = null;
  if (c) await c.end();
}
