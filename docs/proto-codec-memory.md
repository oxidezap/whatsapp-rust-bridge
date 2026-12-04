# Memory cost of the generated protobuf codecs

This study measured the 657-codec artifact at `d5b6b38`. After a six-type workload, lazy construction per type showed median private-memory reductions of 1.91 MiB on Node 22 and 0.93 MiB on Node 26 in the default runs. Node 26's page-commit variation limits the precision of that delta. Removing types outside this workload's reach saved more on Node 22 and broke the public API for callers of those types. The lazy design was an experiment.

## Method

Node 22.22.2 and 26.5.0 ran on Linux with four cores and 16 GB RAM. Bun 1.3.11 built each bundle. The release Wasm was 5,993,200 bytes. Each sample ran in a fresh process, with two GC passes before readings. Arms were interleaved in seeded rotations.

Results use `Private_Dirty` from `/proc/self/smaps_rollup`. V8 page commits produced clusters several MiB apart, especially on Node 26. Where repeat runs disagree, use the post-GC `heapUsed + external` comparison alongside private memory.

## Import costs

The minified published bundle was 1,088,484 bytes. Replacing codec bodies with placeholder exports reduced it by 890,176 bytes, or 81.8%. That is a bundle-size comparison. The following private-memory deltas are separate probes with five repetitions per stage.

| stage | v22.22.2 | v26.5.0 |
|---|---|---|
| `readFileSync` of the 5,993,200 B wasm | +5.73 MiB | +5.72 MiB |
| … then `new WebAssembly.Module(bytes)` | +13.63 MiB | +13.90 MiB |
| … then dropping the Buffer and collecting | +13.61 MiB | +14.03 MiB |
| the same bundle with the wasm bootstrap removed | +11.43 MiB | +7.96 MiB |
| importing the library as published | +19.35 MiB | +16.48 MiB |

The read and compile rows are cumulative within their probe. The JS-only and full-import rows use separate processes. Shared pages and process costs prevent adding or subtracting the rows to assign an exact cost to JS or Wasm. Dropping the input Buffer did not return those private pages in this run.

## Codec reachability

```text
Total message codecs                 657
Enums                                212
Reached by no other codec             74
Closure of Message                   335
Closure of WebMessageInfo            364
Closure of HistorySync               387
Closure of ClientPayload               8
Closure of the ping-pong roots       385
Closure of the proto.ts registry     525
Outside that closure                 132
```

The closure counts transitive encode and decode calls. Even codecs outside the registry closure are available through the public namespace. A generated subset would change that API.

## Codec-only experiment

`bench:codec-memory` used 25 repetitions per arm. All memory columns use median KiB. The `v22 Δ` and `v26 Δ` columns show each arm's before/after delta. The `vs 0` columns compare that delta with the zero-codec baseline.

| arm | codecs | bundle KiB | v22 Δ | vs 0 | v26 Δ | vs 0 |
|---|---|---|---|---|---|---|
| baseline | 0 | 12.9 | 84 | 0 | 428 | 0 |
| | 25 | 35.8 | 464 | +380 | 668 | +240 |
| | 50 | 56.2 | 552 | +468 | 900 | +472 |
| | 100 | 105.7 | 648 | +564 | 852 | +424 |
| | 200 | 203.9 | 1312 | +1228 | 1432 | +1004 |
| | 300 | 291.9 | 1352 | +1268 | 1508 | +1080 |
| ping-pong closure | 385 | 566.9 | 1120 | +1036 | 1676 | +1248 |
| | 400 | 390.1 | 1412 | +1328 | 1236 | +808 |
| | 450 | 441.5 | 3080 | +2996 | 1656 | +1228 |
| | 500 | 495.9 | 3416 | +3332 | 1776 | +1348 |
| registry closure | 525 | 739.7 | 3908 | +3824 | 1752 | +1324 |
| | 550 | 559.2 | 3768 | +3684 | 1916 | +1488 |
| | 646 | 858.7 | 4964 | +4880 | 2100 | +1672 |
| **all, eager** | **657** | **903.1** | **5180** | **+5096** | **2172** | **+1744** |
| **all, lazy (control)** | **657** | **936.4** | **4028** | **+3944** | **2068** | **+1640** |
| 657 as a string literal | 0 | 903.2 | 2136 | +2052 | 2420 | +1992 |
| 657 read from disk | 0 | 13.0 | 1052 | +968 | 1320 | +892 |

The lazy control defers construction while keeping the same bodies and names. It saved 1.13 MiB on Node 22 and 0.10 MiB on Node 26. The disk-string control holds the minified codec as text. The string literal also retains the source module.

## Library experiment

`bench:codec-memory:in-situ` used 15 repetitions per arm. Deltas are median KiB. Each `+touch` arm is compared with `stock +touch` after the same handshake and message codec calls.

| arm | v22 Δ | v26 Δ | what it changes |
|---|---|---|---|
| **textcut** | **−2512** | **−1332** | 657 codec bodies gone; export names and namespace work identical |
| cut (385 kept, rest stubbed) +touch | −1100 | −20 | codec bodies gone for the removed types, names kept |
| **cut-real (385 kept) +touch** | **−3972** | **−2356** | the removed types and their enums are not there at all |
| lazycodecs +touch | −824 | +292 | codec objects deferred, `proto` assembled eagerly |
| lazyns +touch | −904 | −712 | codecs eager, the whole tree on the first read of `proto` |
| lazyboth +touch | −1656 | −96 | both, whole-tree |
| lazyns-pertype +touch | −52 | −132 | codecs eager, one lazy getter per type |
| **lazyboth-pertype +touch** | **−1960** | **−948** | both deferred per type |
| textcut-lazyns | −4496 | −3480 | the floor |

Four runs on Node 26 reused the same artifacts.

| arm | v26 run 1 | run 2 | run 3 | run 4 |
|---|---|---|---|---|
| cut +touch | −336 | **+3276** | −404 | −20 |
| cut-real +touch | −2324 | −464 | −420 | −2356 |
| lazyns-pertype +touch | +28 | −196 | −24 | −132 |
| **lazyboth-pertype +touch** | **−1096** | **−1016** | **−952** | **−948** |

On Node 22 each arm stayed within about 200 KiB across repeats. On Node 26 the stock samples spanned 16,860 to 21,128 KiB. The retained-memory totals reproduced across all four runs.

Retained memory is the post-GC sum of `heapUsed` and `external`, in KiB.

| arm | v22 retained | vs base | v26 retained | vs base |
|---|---|---|---|---|
| stock | 6992 | 0 | 4629 | 0 |
| stock +touch | 7115 | 0 | 4751 | 0 |
| **textcut** | **5201** | **−1791** | **3894** | **−735** |
| cut +touch | 6461 | −654 | 5157 | +406 |
| **cut-real +touch** | **5466** | **−1649** | **4135** | **−616** |
| lazyboth +touch | 7481 | +366 | 5042 | +291 |
| **lazyboth-pertype +touch** | **6729** | **−386** | **4233** | **−518** |
| textcut-lazyns | 4508 | −2484 | 3196 | −1433 |

### V8 flag controls

Each arm ran four times under `NODE_FLAGS=--predictable`.

| arm | v22 Δ | v26 Δ |
|---|---|---|
| textcut | −2580 | **+1660** |
| cut +touch | −1120 | −388 |
| **cut-real +touch** | **−3760** | **−436** |
| lazycodecs +touch | −714 | +224 |
| lazyns +touch | −524 | −786 |
| lazyboth +touch | −1450 | −172 |
| lazyns-pertype +touch | +348 | −4 |
| **lazyboth-pertype +touch** | **−1960** | **−876** |
| textcut-lazyns | −4250 | **−218** |

The second control used `NODE_FLAGS="--predictable-gc-schedule --single-threaded-gc"`.

| arm | v22 Δ | v26 Δ |
|---|---|---|
| textcut | −2476 | −5754 |
| **cut-real +touch** | **−4144** | **−4364** |
| lazyns +touch | −22 | +214 |
| lazyboth +touch | −1082 | −3650 |
| **lazyboth-pertype +touch** | **−1978** | **−2214** |
| textcut-lazyns | −4584 | −5136 |

The Node 26 `textcut` sign flipped with predictable mode and stayed negative with the GC-only flags. This makes body removal sensitive to the V8 configuration. Per-type lazy construction saved memory in every tested configuration, with a variable magnitude on Node 26.

## Design tradeoffs

- The eager namespace reads every export, so deferring just codec construction saves little. Deferring the whole namespace shifts that work to the first property read.
- `cut-real` removes types and unused nested enums. In the tested subset, 120 of 270 top-level names disappeared. Two enum-only parents remained because kept messages reference them. `cut` and `textcut` retain exports that throw and are controls only.
- Per-type getters defer both wrappers and codec construction. The equivalence harness covered 8,133 namespace paths, all 657 codecs, 858 nested message fields, historic aliases, and forward-compatible carriers. It also checked that 250 types remained lazy after import and 244 after the workload.

### Observable changes in the lazy experiment

Existing codec calls and TypeScript declarations retain the same surface. Before a type materializes, property operations differ.

| Operation | Effect |
| --- | --- |
| Read the descriptor | The property starts as an accessor. |
| Enumerate keys | The set of keys is the same and the order differs. |
| Sloppy assignment after freezing | The setter throws instead of silently refusing the write. |
| Replace a value with `defineProperty` after sealing | The sealed accessor cannot become a data property. |
| Replace a value with `defineProperty` before sealing | Omitting attributes defaults the new property's writability to false. |
| `Reflect.set` on the frozen namespace | The setter throws instead of returning false. |
| `Reflect.set` through a non-extensible overlay | The setter throws instead of returning false. |
| `Reflect.set` with a receiver property that rejects the write | The result is true instead of false. Both paths leave the receiver unchanged. |
| `defineProperty` with only `writable: false` | The accessor becomes a data property with value undefined. |

The prototype tests also cover first reads after freezing, stable wrapper identity, and overlay writes. Preserve descriptors while assembling nested namespaces. Reading a parent or assigning a nested namespace can materialize getters before use.

## Running it

```sh
bun run bench:codec-memory
bun run build:wasm
bun run bench:codec-memory:in-situ
bun run bench:codec-memory:equivalence
bun run bench:codec-memory:import-stages
bun run benches/codec-memory/slice.ts
```

`REPS`, `NODE_BIN` and `NODE_FLAGS` override defaults. `slice.ts` checks that keeping all codecs reproduces the generated file byte for byte. See the separate [Wasm artifact study](wasm-artifact-private-memory.md) for module memory.
