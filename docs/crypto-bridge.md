# Synchronous crypto exports

Both entrypoints export `aesGcm256Encrypt`, `aesGcm256Decrypt` and `sha256`. Call `initWasmEngine()` before AES-GCM to select the provider before the first call. The provider is scoped to one Wasm runtime and installed once there. Call `initWasmEngine(undefined, callbacks)` before creating a client, because each client retains the provider it starts with.

With `initWasmEngine(undefined, callbacks)`, small AES payloads use Rust and large ones use the host callbacks. The bridge checks callback output lengths. Crypto exports return `Uint8Array`, and AES-GCM encryption appends a 16-byte tag to the ciphertext. Invalid key, nonce or tag shapes produce `invalid-argument` errors. Provider and authentication failures produce `crypto` errors. SHA-256 uses Rust.

```sh
bun run build
bun test tests/crypto-exports.test.ts tests/device-account-authority.test.ts
bun run benches/crypto.ts
CRYPTO_PROVIDER=host bun run benches/crypto.ts
```

The tests cover known answers, Rust and callback parity, host loading and initialization. Provider parity runs in separate processes.

## Local measurements

An earlier release build on Linux arm64 with Bun 1.4.2 measured the following at 1 MiB.

| Provider | AES-GCM encrypt | AES-GCM decrypt |
| --- | ---: | ---: |
| Rust | 46.179 ms | 36.969 ms |
| Host | 3.046 ms | 4.342 ms |

SHA-256 took 8.517 ms. The artifact had 5,939,830 Wasm bytes and 1,279,121 bytes in `dist/bridge.js`. Its largest Wasm function was 100,514 bytes against a 110,000-byte limit. The 8.36 MB package exceeded the existing, toolchain-sensitive 8.30 MB budget. That budget was unchanged for these exports. Re-run `bun run check:size` with the CI toolchain before release.
