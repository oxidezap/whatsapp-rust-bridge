/**
 * Gated business directory reads on a fresh, never-connected client.
 *
 * Coverage boundary: this exercises the exported WASM methods and the
 * discriminated result shapes with readiness delegated to the SDK core
 * client constructed in-process. A fresh client has never completed an
 * app-state sync, so every read must report incomplete and carry no
 * payload. Complete states are not reachable here: discharging the
 * directory snapshot requires a real app-state sync through the core
 * pipeline, which the SDK's own tests drive internally; no production
 * hook is added to manufacture one from JavaScript.
 */

import { describe, test, expect, beforeAll } from "bun:test";
import { initWasmEngine, createWhatsAppClient } from "../dist/index.js";
import { createHttp } from "./helpers.js";

beforeAll(() => {
  initWasmEngine();
});

describe("gated business directory reads on a fresh client", () => {
  test("report incomplete without payloads before any sync", async () => {
    const client = await createWhatsAppClient(
      { connect() {}, send() {}, disconnect() {} },
      createHttp(),
    );
    try {
      expect(await client.getBusinessAgentsIfComplete()).toEqual({ state: "incomplete" });
      expect(await client.getAssignedAgentIfComplete("15550000001@s.whatsapp.net")).toEqual({
        state: "incomplete",
      });
      expect(await client.getAssignedChatsIfComplete("agent-1")).toEqual({ state: "incomplete" });
    } finally {
      await client.disconnect();
    }
  });
});
