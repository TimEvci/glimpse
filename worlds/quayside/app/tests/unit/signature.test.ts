import { describe, expect, it } from "vitest";
import { signPayload, verifySignature } from "@/lib/signature";

const secret = "whsec_unit";
const body = JSON.stringify({ id: "evt_1" });
const t = 1_780_000_000;

describe("webhook signature", () => {
  it("accepts a valid signature", () => {
    expect(verifySignature(secret, signPayload(secret, t, body), body, t + 10)).toBe(true);
  });

  it("rejects a tampered body, a wrong secret, a stale timestamp and junk", () => {
    const header = signPayload(secret, t, body);
    expect(verifySignature(secret, header, body + " ", t)).toBe(false);
    expect(verifySignature("other", header, body, t)).toBe(false);
    expect(verifySignature(secret, header, body, t + 301)).toBe(false);
    expect(verifySignature(secret, null, body, t)).toBe(false);
    expect(verifySignature(secret, "t=1,v1=zz", body, t)).toBe(false);
  });
});
