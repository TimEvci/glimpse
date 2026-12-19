import { startFakepay } from "./server";

const e = process.env;
startFakepay({
  port: Number(e.FAKEPAY_PORT ?? 4010),
  apiKey: e.FAKEPAY_API_KEY ?? "fk_test_quayside",
  webhookSecret: e.FAKEPAY_WEBHOOK_SECRET ?? "whsec_quayside_test",
  webhookUrl: e.FAKEPAY_WEBHOOK_URL ?? "http://127.0.0.1:3100/api/webhooks/fakepay",
  webhookDelayMs: Number(e.FAKEPAY_WEBHOOK_DELAY_MS ?? 250),
  log: (l) => console.log(l),
}).then((s) => {
  console.log(`fakepay listening on ${s.url}`);
  const stop = () => s.close().then(() => process.exit(0));
  process.on("SIGINT", stop);
  process.on("SIGTERM", stop);
});
