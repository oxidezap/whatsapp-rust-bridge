import { expect, test } from "bun:test";
import { createWhatsAppClient } from "../dist/index.js";

test("presence policy rejects anything but automatic or manual before constructing adapters", async () => {
  for (const presencePolicy of ["Manual", "off", "", true, 1, {}]) {
    await expect(createWhatsAppClient(
      {} as never, {} as never, null, null, null, null, null, null,
      { presencePolicy } as never,
    )).rejects.toMatchObject({ kind: "invalid-argument", field: "policies" });
  }
  const policies = { get presencePolicy(): "manual" { throw new Error("getter"); } };
  await expect(createWhatsAppClient(
    {} as never, {} as never, null, null, null, null, null, null, policies,
  )).rejects.toMatchObject({ kind: "invalid-argument", field: "policies" });
});
