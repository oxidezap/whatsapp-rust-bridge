# @oxidezap/whatsapp-rust-bridge

[![npm version](https://img.shields.io/npm/v/@oxidezap/whatsapp-rust-bridge)](https://www.npmjs.com/package/@oxidezap/whatsapp-rust-bridge)

The JavaScript and WebAssembly bridge for [whatsapp-rust](https://github.com/oxidezap/whatsapp-rust). It exposes WhatsApp clients, binary and protobuf codecs, Signal and app-state operations. Audio, image and sticker utilities are optional Cargo features for source builds.

## Installation

```sh
npm install @oxidezap/whatsapp-rust-bridge
```

Node and Bun load the bundled Wasm through the default entrypoint.

```ts
import { createWhatsAppClient } from "@oxidezap/whatsapp-rust-bridge";
```

### Host-loaded runtimes

On hosts that supply Wasm, initialize the package through `/host`. Workerd and Wrangler can load the static import as a `WebAssembly.Module`.

```ts
import wasm from "@oxidezap/whatsapp-rust-bridge/wasm";
import { initSync, createWhatsAppClient } from "@oxidezap/whatsapp-rust-bridge/host";

initSync({ module: wasm });
```

Call `initSync` once per isolate. On workerd, create clients inside a request handler so `crypto.getRandomValues` is available.

## Persistent storage

Persistent hosts implement `get`, `set`, `delete`, `commitPatch`, `commitSnapshot`, `touchTcTokenSenderTimestamp` and `storeReceivedTcToken` from `JsStoreCallbacks`. Client construction validates them before storage I/O and uses `kind: "invalid-argument"` and `field: "store"` for missing or non-function callbacks. The in-memory backend needs no callbacks.

- `commitPatch` writes the version, MACs and requested self-index updates atomically.
- `commitSnapshot(name, state, entries, maintainIndex)` shares the transaction or lock used by `commitPatch`. Replace the `mutation_mac` rows with the exact `name + ":"` prefix and write `state` to `sync_version[name]`. When `maintainIndex` is true, replace the same prefix in `meta[mutation_mac_keys]` in that transaction. Empty `entries` clear the collection's MAC rows and still write the version.
- Token callbacks merge against the latest row and preserve the other timestamp and token fields. Timestamps are signed decimal i64 strings. Use a transaction, CAS or a lock shared by all writers of that device, including other adapters or processes.

Resolve writes at the host's persistence boundary and propagate errors. The generated declarations specify the key and byte layouts.

ADV identity recovery requires complete, account-scoped `listKeys` with `capabilities.enumerate: true`, including historical records. Propagate scan errors. Recovery fails with a storage error when enumeration is unavailable. A successful partial result can leave stale state behind. The in-memory backend supports enumeration.

## Preview builds

Use the [preview URL](https://pkg.pr.new/~/oxidezap/whatsapp-rust-bridge) from a PR or pin a commit to test it. Previews use version `0.0.0-preview-<sha>`. Use npm releases in production.

## Development

Build with `bun run build`. Source paths in diagnostics are normalized to `bridge`, `core`, crate/version and `rust/library`, with filenames and line numbers retained.

[Contributor guide](AGENTS.md) · [Crypto exports](docs/crypto-bridge.md) · [Numeric input](docs/proto-numeric-input.md) · [Measurements](docs) · [Changelog](CHANGELOG.md)
