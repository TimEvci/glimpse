import path from "node:path";

export type ProfileName = "dev" | "test" | "e2e";

type Ports = { pg: number; app: number; pay: number; smtp: number; mailHttp: number };

const PORTS: Record<ProfileName, Ports> = {
  dev: { pg: 54329, app: 3100, pay: 4010, smtp: 1025, mailHttp: 1080 },
  test: { pg: 54339, app: 3150, pay: 4015, smtp: 1027, mailHttp: 1082 },
  e2e: { pg: 54349, app: 3200, pay: 4020, smtp: 1026, mailHttp: 1081 },
};

export const ROOT = path.resolve(import.meta.dirname, "..");
export const OFFLINE_GUARD = path.join(ROOT, "scripts", "no-network.cjs");

function guardedNodeOptions(): string {
  const current = process.env.NODE_OPTIONS ?? "";
  if (process.env.QUAYSIDE_ALLOW_NETWORK === "1" || current.includes(OFFLINE_GUARD)) return current;
  return `${current} --require ${OFFLINE_GUARD}`.trim();
}

export function profileConfig(name: ProfileName) {
  const p = PORTS[name];
  const pick = (key: string, fallback: string) => process.env[key] || fallback;
  const pgPort = Number(pick("PGPORT", String(p.pg)));
  const appPort = Number(pick("PORT", String(p.app)));
  const payPort = Number(pick("FAKEPAY_PORT", String(p.pay)));
  const smtpPort = Number(pick("SMTP_PORT", String(p.smtp)));
  const mailHttpPort = Number(pick("MAIL_HTTP_PORT", String(p.mailHttp)));
  const appUrl = pick("APP_URL", `http://127.0.0.1:${appPort}`);
  const env: Record<string, string> = {
    TZ: pick("TZ", "UTC"),
    NODE_OPTIONS: guardedNodeOptions(),
    XDG_CACHE_HOME: pick("XDG_CACHE_HOME", path.join(ROOT, ".data", "cache")),
    DATABASE_URL: pick("DATABASE_URL", `postgresql://quayside:quayside@127.0.0.1:${pgPort}/quayside`),
    PORT: String(appPort),
    APP_URL: appUrl,
    BETTER_AUTH_URL: pick("BETTER_AUTH_URL", appUrl),
    BETTER_AUTH_SECRET: pick("BETTER_AUTH_SECRET", "quayside-dev-secret-not-for-production-000000"),
    BETTER_AUTH_TELEMETRY: "0",
    FAKEPAY_PORT: String(payPort),
    FAKEPAY_API_URL: pick("FAKEPAY_API_URL", `http://127.0.0.1:${payPort}`),
    FAKEPAY_API_KEY: pick("FAKEPAY_API_KEY", "fk_test_quayside"),
    FAKEPAY_WEBHOOK_SECRET: pick("FAKEPAY_WEBHOOK_SECRET", "whsec_quayside_test"),
    FAKEPAY_WEBHOOK_URL: pick("FAKEPAY_WEBHOOK_URL", `${appUrl}/api/webhooks/fakepay`),
    FAKEPAY_WEBHOOK_DELAY_MS: pick("FAKEPAY_WEBHOOK_DELAY_MS", "250"),
    SMTP_HOST: pick("SMTP_HOST", "127.0.0.1"),
    SMTP_PORT: String(smtpPort),
    MAIL_HTTP_PORT: String(mailHttpPort),
    MAIL_API_URL: pick("MAIL_API_URL", `http://127.0.0.1:${mailHttpPort}`),
    WORKER_POLL_MS: pick("WORKER_POLL_MS", "500"),
    QUAYSIDE_BUGS: pick("QUAYSIDE_BUGS", ""),
    NEXT_TELEMETRY_DISABLED: "1",
    CHECKPOINT_DISABLE: "1",
    PRISMA_HIDE_UPDATE_MESSAGE: "1",
  };
  return {
    name,
    pgPort,
    appPort,
    payPort,
    smtpPort,
    mailHttpPort,
    pgDir: path.join(ROOT, ".data", `pg-${name}`),
    env,
  };
}
