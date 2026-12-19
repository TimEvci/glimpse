import { describe, expect, it } from "vitest";
import { createChargeStore, DECLINED_CARD } from "../../services/fakepay/core";

const req = { amount: 1000, currency: "USD", reference: "inv_1", card: "4242424242424242" };

describe("fakepay charge store", () => {
  it("replays the same charge for the same key and body", () => {
    const store = createChargeStore(() => 0);
    const a = store.create("k1", req);
    const b = store.create("k1", req);
    expect(a.kind).toBe("created");
    expect(b.kind).toBe("replayed");
    expect(a.kind !== "invalid" && a.kind !== "conflict" && b.kind === "replayed" && a.charge.id === b.charge.id).toBe(true);
    expect(store.list()).toHaveLength(1);
  });

  it("rejects a reused key with a different body", () => {
    const store = createChargeStore(() => 0);
    store.create("k1", req);
    expect(store.create("k1", { ...req, amount: 2000 }).kind).toBe("conflict");
  });

  it("declines the decline test card and validates input", () => {
    const store = createChargeStore(() => 0);
    const r = store.create("k2", { ...req, card: DECLINED_CARD });
    expect(r.kind === "created" && r.charge.status).toBe("failed");
    expect(store.create("", req).kind).toBe("invalid");
    expect(store.create("k3", { ...req, amount: 0 }).kind).toBe("invalid");
  });
});
