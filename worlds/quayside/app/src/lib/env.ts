function read(name: string, fallback: string): string {
  const v = process.env[name];
  return v === undefined || v === "" ? fallback : v;
}

export const env = {
  get databaseUrl() {
    return read("DATABASE_URL", "postgresql://quayside:quayside@127.0.0.1:54329/quayside");
  },
  get appUrl() {
    return read("APP_URL", "http://127.0.0.1:3100");
  },
  get authSecret() {
    return read("BETTER_AUTH_SECRET", "quayside-dev-secret-not-for-production-000000");
  },
  get fakepayApiUrl() {
    return read("FAKEPAY_API_URL", "http://127.0.0.1:4010");
  },
  get fakepayApiKey() {
    return read("FAKEPAY_API_KEY", "fk_test_quayside");
  },
  get fakepayWebhookSecret() {
    return read("FAKEPAY_WEBHOOK_SECRET", "whsec_quayside_test");
  },
  get smtpHost() {
    return read("SMTP_HOST", "127.0.0.1");
  },
  get smtpPort() {
    return Number(read("SMTP_PORT", "1025"));
  },
  get mailFrom() {
    return read("MAIL_FROM", "Quayside <billing@quayside.test>");
  },
};
