import {
  createWhatsAppClient,
  createWhatsAppClientWithNativeStore,
  initWasmEngine,
  NativeStoreOwner,
} from "../../dist/index.js";

process.on("uncaughtException", (error) => {
  console.error(error);
  process.exit(1);
});

// Mode "owner" additionally proves the socket-owned native backend
// stays claimed through the pending logout. The default mode keeps
// the original free-during-logout coverage on the plain factory.
// Both modes share the same checkpoint ordering: no timer, no network.
const mode = process.argv[2] ?? "";

initWasmEngine();
let logoutEntered!: () => void;
const logoutCheckpoint = new Promise<void>((resolve) => {
  logoutEntered = resolve;
});
const transport = { connect() {}, send() {}, disconnect() {} };
const http = { execute: async () => ({ statusCode: 0, body: new Uint8Array() }) };
const onEvent = (event: { type?: string }) => {
  if (event.type === "logged_out") logoutEntered();
};
const owner = mode === "owner" ? new NativeStoreOwner() : undefined;
const client = owner
  ? await createWhatsAppClientWithNativeStore(owner, transport, http, onEvent)
  : await createWhatsAppClient(transport, http, onEvent);

// The event is dispatched by core logout before its final disconnect. Free
// only after logout has entered the core path, while its bridge promise is
// still pending. No timer is involved: the checkpoint is the ordering.
const logout = client.logout();
await logoutCheckpoint;
client.free();

if (owner) {
  // While that logout is still pending, the same owner must not back a
  // second client yet. The sibling factory claims synchronously, so
  // this attempt is decided in this same slice, before any await can
  // let the pending logout settle first.
  const duringError = await createWhatsAppClientWithNativeStore(owner, transport, http, onEvent).then(
    () => null,
    (error) => error,
  );
  if ((duringError as { kind?: string } | null)?.kind !== "invalid-argument") {
    throw new Error(`expected invalid-argument while logout pending, got ${JSON.stringify(duringError)}`);
  }
  if ((duringError as { field?: string } | null)?.field !== "nativeStoreOwner") {
    throw new Error(`expected field nativeStoreOwner while logout pending, got ${JSON.stringify(duringError)}`);
  }
}

await logout;

if (owner) {
  // After the pending logout settles, the same owner backs the next client.
  const next = await createWhatsAppClientWithNativeStore(owner, transport, http, onEvent);
  await next.disconnect();
  next.free();
  owner.free();
}
