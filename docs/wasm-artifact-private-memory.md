# Wasm artifact size and private memory

This study measured how much private memory Node retains after compiling the bridge's Wasm. The default artifact was 5.24 MiB on disk and retained 6.72 MiB after compile. The minimal feature set retained 5.49 MiB.

The [benchmark scripts](../benches/wasm-module-rss) ran on Node 26.5.0 and Linux x64. Results are medians of eight repetitions with artifacts measured round-robin.

## Metric

`Private_Dirty` measures private pages that stay private when multiple processes import the module. In the `pair.mjs` probe, adding a second process moved about 0.75 MiB of Node's clean mapped pages into shared memory. Private dirty memory stayed near 21.6 MiB. The Node entrypoint reads Wasm into a buffer, and V8 keeps its own copy.

## Compile and instantiate

| artifact | code MiB | file MiB | functions | compile ΔPriv_Dirty | retained ΔPriv_Dirty |
|---|---|---|---|---|---|
| `minimal` (no default features) | 3.80 | 4.22 | 9 164 | 5.47 ±0.07 | **5.49 ±0.07** |
| `default`, `wasm-opt -Oz` | 4.65 | 5.14 | 12 713 | 6.67 ±0.07 | 6.69 ±0.07 |
| **`default` (what ships)** | 4.75 | 5.24 | 11 684 | 6.70 ±0.04 | **6.72 ±0.04** |
| `default`, `wasm-opt -O2` | 4.78 | 5.27 | 12 434 | 6.75 ±0.04 | 6.77 ±0.04 |
| `default + image` | 5.19 | 5.77 | 12 572 | 7.35 ±0.06 | 7.37 ±0.06 |
| `default`, `wasm-opt -O0` | 5.20 | 5.72 | 25 939 | 8.28 ±0.02 | 8.30 ±0.03 |
| `default + audio,image,sticker` | 5.61 | 6.30 | 13 482 | 7.97 ±0.05 | 7.99 ±0.05 |

Retained measurements were taken after dropping the input bytes and letting the heap settle. The fit across seven artifacts was:

```text
retained Private_Dirty = 1.052 × wire bytes + 78.2 B × functions + 0.35 MiB
R² = 0.9993, residuals ≤ 0.044 MiB
```

The `-O0` and `+image` builds have nearly equal code sizes. The former retains about 1 MiB more and has about twice as many functions. Use both file size and function count when comparing builds.

The `--mode=instantiate` probe adds an instance using stub imports. Initial linear memory adds about 1 MiB to the default build.

| artifact | retained Private_Dirty, compile | + instance |
|---|---|---|
| `minimal` | 5.46 ±0.06 | 6.28 ±0.07 |
| `default` | 6.71 ±0.07 | 7.71 ±0.05 |
| `default + audio,image,sticker` | 7.99 ±0.05 | 9.25 ±0.07 |

## Code by crate

`attribute.mjs` groups function bodies by crate from the Wasm name section. This uses the profiling build with LTO off, before wasm-opt merges bodies.

| share | crate |
|---|---|
| 17.5% | `waproto`, generated WhatsApp codecs |
| 17.1% | `whatsapp-rust` |
| 10.6% | `core` |
| 10.6% | `wacore` |
| 8.1% | `js_sys`, mostly `future_to_promise` monomorphizations |
| 5.5% | **`whatsapp-rust-bridge`** |
| 5.2% | `alloc` |
| 4.1% | `wacore-libsignal` |
| 3.2% | `hashbrown` |
| 3.0% | `serde_json` |
| 2.5% | `serde-wasm-bindgen` |
| 1.9% | `wacore-binary` |

Core paths reachable from `connect()`, including history sync, app state and media download, stay linked even if their optional bridge methods are disabled.

## Feature costs

Turning off all default client domains leaves connection and messaging and saves 1.23 MiB in the compile-only probe.

| | code MiB | file MiB | functions | retained Private_Dirty |
|---|---|---|---|---|
| default | 4.75 | 5.24 | 11 684 | 6.72 MiB |
| no default features | 3.80 | 4.22 | 9 164 | 5.49 MiB |
| | −0.95 | −1.02 | −2 520 | **−1.23 MiB per process** |

The next run dropped one feature at a time. Shared code can remain reachable through other features, so individual savings do not add up to the combined saving.

| feature off | code MiB | file MiB | functions | retained Private_Dirty | saved |
|---|---|---|---|---|---|
| — (`default`) | 4.75 | 5.24 | 11 684 | 6.71 ±0.07 | — |
| `client-signal` | 4.45 | 4.93 | 11 013 | 6.39 ±0.06 | 0.32 MiB |
| `client-groups` | 4.61 | 5.09 | 11 267 | 6.55 ±0.07 | 0.16 MiB |
| `client-newsletter` | 4.68 | 5.16 | 11 435 | 6.60 ±0.05 | 0.11 MiB |
| `legacy-session` | 4.68 | 5.17 | 11 614 | 6.62 ±0.04 | 0.09 MiB |
| `client-chat-actions` | 4.69 | 5.17 | 11 449 | 6.62 ±0.04 | 0.09 MiB |
| `client-contacts` | 4.67 | 5.16 | 11 392 | 6.63 ±0.06 | 0.08 MiB |
| `client-media` | 4.69 | 5.18 | 11 519 | 6.65 ±0.03 | 0.06 MiB |
| `client-business` | 4.67 | 5.16 | 11 529 | 6.66 ±0.08 | 0.05 MiB |

`audio`, `image`, `sticker` and `memory-profiling` are already opt-in. The wider artifact sweep above separates byte size from function count better than the small feature sweep.

## Source builds

The npm package ships one feature set. To choose domains, build from source.

```sh
cargo build --release --target wasm32-unknown-unknown --no-default-features --features client-media,client-groups
```

Use `benches/wasm-module-rss/build-variant.sh` for variants. Confirm the generated declarations with `skipLibCheck: false`. A disabled domain's methods and declarations should both disappear. `getEnabledFeatures()` keeps its existing shape.
