import { expect, test } from "bun:test";
import { createWhatsAppClient } from "../dist/index.js";

const transport = { connect() {}, send() {}, disconnect() {} };
const http = { async execute(): Promise<never> { throw new Error("unexpected HTTP"); } };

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

test("presence policy is optional and takes either value", async () => {
  for (const policies of [{}, { presencePolicy: undefined }, { presencePolicy: "automatic" }, { presencePolicy: "manual" }] as const) {
    const client = await createWhatsAppClient(transport, http, null, null, null, null, null, null, policies);
    await client.disconnect();
    client.free();
  }
});
