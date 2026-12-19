import { expect, FAKEPAY_URL, MAIL_URL, test } from "./fixtures";

test("the app, fakepay and the mail catcher run with the offline guard loaded", async ({ request }) => {
  for (const url of ["/api/health", `${FAKEPAY_URL}/health`, `${MAIL_URL}/health`]) {
    const res = await request.get(url);
    expect(await res.json(), url).toEqual({ ok: true, offlineGuard: true });
  }
});
