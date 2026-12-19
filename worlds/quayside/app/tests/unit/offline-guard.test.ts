import { describe, expect, it } from "vitest";

describe("offline guard", () => {
  it("is loaded in test workers and refuses connections that leave the machine", async () => {
    await expect(fetch("http://192.0.2.1/")).rejects.toMatchObject({ cause: { code: "EQUAYSIDEOFFLINE" } });
    await expect(fetch("http://example.test/")).rejects.toMatchObject({ cause: { code: "EQUAYSIDEOFFLINE" } });
  });
});
