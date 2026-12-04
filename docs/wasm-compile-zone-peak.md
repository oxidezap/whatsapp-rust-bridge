# Wasm compile memory and the inlining cap

The release build uses `--one-caller-inline-max-function-size 2000`. In a paired eager compile, the cap saved 4.2 MiB of private memory. In a separate baileyrs connect workload, it saved 18.41 MiB of USS after connect. The short-message decode probe showed a roughly 1–2% cost. These measurements use different workloads and memory windows.

## The artifact

Attribution uses the published 0.11.0 Wasm, 5,512,857 bytes and 11,688 functions. A named build at core `8cea605`, wasm-bindgen 0.2.126 and Binaryen 117 reproduced the code section. That build kept names with `strip = "none"`, `wasm-bindgen --keep-debug` and `wasm-opt -g` in place of `--strip-debug`.

| index | body | name |
|---|---|---|
| `#2102` | 177,110 B | `<waproto::whatsapp::Message as buffa::message::Message>::merge_to_limit::<&[u8]>` |
| `#183` | 132,324 B | `<whatsapp_rust_bridge::wasm_client::JsEventHandler>::new::{closure#0}` |
| `#3305` | 69,931 B | `<whatsapp_rust::handlers::notification::NotificationHandler as StanzaHandler>::handle::{closure#0}` |

Before wasm-opt the largest function was 44,844 bytes. Single-reference inlining assembled the large bodies from generated decoders, serde calls and async poll functions. Waproto owns `#2102`, the bridge owns the event consumer `#183`, and core owns the notification handler `#3305`. These bodies are optimizer output. Splitting their Rust source into single-use helpers leaves wasm-opt free to fold the helpers back into the caller.

| surviving root | own | + single-reference callees | closure | post-wasm-opt |
|---|---|---|---|---|
| `waproto::…::Message::merge_to_limit` | 240 B | 346 fns | 186,419 B | 177,110 B |
| `JsEventHandler::new::{closure#0}` | 6,501 B | 522 fns | 144,320 B | 132,334 B |
| `NotificationHandler::handle::{closure#0}` | 142 B | 70 fns | 71,896 B | 69,941 B |

## Measuring the zone peak

Run the [size](../scripts/wasm-fn-sizes.mjs) and [zone peak](../scripts/wasm-zone-peak.mjs) scripts against the artifact.

```sh
node scripts/wasm-fn-sizes.mjs pkg/whatsapp_rust_bridge_bg.wasm
node scripts/wasm-zone-peak.mjs pkg/whatsapp_rust_bridge_bg.wasm --reps 15 --serial
node scripts/wasm-zone-peak.mjs pkg/whatsapp_rust_bridge_bg.wasm --reps 15 --parallel
```

The probe reads V8's `peak_malloced_memory` during eager compilation. Serial mode isolates the most expensive function and reproduced across 15 runs. Parallel results depend on V8 scheduling. `--liftoff-only` did not change this statistic in the comparison.

Stubbing a body with `unreachable` preserves the index space. Fifteen runs per row on the published artifact showed the three bodies accounted for about 38% of the serial peak and 41% of the parallel peak.

| module | zone peak, serial | zone peak, parallel (median) | private after (median) |
|---|---|---|---|
| shipped | 7.894 MiB | 17.788 MiB | 52.883 MiB |
| minus `#2102` | 7.343 MiB | 13.338 MiB | 48.492 MiB |
| minus all three | 4.877 MiB | 10.426 MiB | 47.094 MiB |
| every body stubbed | 0.282 MiB | 0.382 MiB | 14.695 MiB |

## Inlining sweep

`-ocimfs` is shorthand for wasm-opt's `--one-caller-inline-max-function-size`. The value in each row is the cap used for that arm. The sweep uses core `7c971c82`. All arms share one Cargo build and one wasm-bindgen output. Serial peaks use three runs. Parallel peaks and private-memory results are medians of fifteen runs.

| `-ocimfs` | functions | code bytes | largest body | zone, serial | zone, parallel | private |
|---|---|---|---|---|---|---|
| *(none, `-1`)* | 11,733 | 4,990,667 | 177,110 B | 7.894 MiB | 18.882 MiB | 52.555 MiB |
| 8000 | 11,745 | +81 | 121,900 B | 4.956 MiB | 13.463 MiB | 50.164 MiB |
| 4000 | 11,764 | +143 | 101,933 B | 3.716 MiB | 10.474 MiB | 47.938 MiB |
| **2000** | **11,797** | **+158** | **87,456 B** | **3.528 MiB** | **9.411 MiB** | **48.383 MiB** |
| 1000 | 11,870 | +858 | 87,456 B | 3.237 MiB | 7.630 MiB | 47.965 MiB |
| 500 | 12,112 | −3,009 | 79,420 B | 2.987 MiB | 5.807 MiB | 47.906 MiB |
| 200 | 12,892 | −15,797 | 59,509 B | 1.904 MiB | 4.276 MiB | 48.586 MiB |

Private memory leveled off between 4000 and 2000. The connect test used 2000 and the project kept that measured setting. Lower caps reduced compilation peaks further, with little change in retained memory. Parallel compile medians ranged from 87 to 101 ms without a clear ordering.

### Decode cost

The probe used a temporary decode export and a 437-byte `ExtendedTextMessage`. It ran 15,000 decodes per sample and 11 samples per round over 21 rotated rounds. The uncapped module ran twice under different names as a control.

| `-ocimfs` | best ns/decode | paired median | rounds slower |
|---|---|---|---|
| *(none)* | 2,894.8 | — | — |
| 8000 | 2,926.7 | +1.3 % | 14/21 |
| 4000 | 2,940.7 | +1.3 % | 14/21 |
| 2000 | 2,984.9 | +2.3 % | 15/21 |
| 1000 | 3,004.9 | +1.2 % | 13/21 |
| 500 | 2,966.0 | +1.0 % | 13/21 |
| 200 | 2,928.8 | +1.6 % | 13/21 |
| *control: uncapped, twice* | 2,927.2 vs 2,926.8 | +0.6 % | 11/21 |

Capped arms cost about 1–2% per short-message decode. The control and variation across rounds prevent ranking the caps by those differences. The probe did not cover larger messages or saturation.

## Why the build keeps `--converge`

All variants used one wasm-bindgen output and Binaryen 117. The two full-list runs were byte-identical and varied in optimizer time by 1.6%.

| arm | wasm-opt | package bytes | functions | code bytes | largest body |
|---|---:|---:|---:|---:|---:|
| full list | 459.3s | 5,614,492 | 11,965 | 5,079,513 | 87,791 B |
| full list, again | 452.2s | 5,614,492 | 11,965 | 5,079,513 | 87,791 B |
| minus `--converge` | **281.6s** | **5,599,273** | 12,697 | 5,062,831 | **87,687 B** |
| minus `--gufa-optimizing` | 403.5s | 5,616,893 | 11,975 | 5,081,883 | 87,791 B |
| minus `--inlining-optimizing` | 450.8s | 5,614,670 | 11,967 | 5,079,686 | 87,791 B |
| minus `--merge-similar-functions` | 497.2s | 5,671,645 | 12,368 | 5,136,045 | 87,687 B |

A second decode probe used a 430-byte message, 20,000 decodes per sample and 15 samples per rotated round. The full-list module ran twice as a control.

| arm | best ns/decode | paired median vs full | rounds slower |
|---|---:|---:|---:|
| full list | 1,294.3 | | |
| *control: full list, twice* | 1,282.2 | +0.1 % | 24/45 |
| minus `--converge` | 1,324.5 | **+2.6 %** | **31/45** |

Removing `--converge` cut optimizer time by 38% and the package by 15,219 bytes. It cost about 2% per short-message decode and reduced the largest body by 104 bytes. The release keeps the pass.

## Connect workload

The consumer's `wabench` ping-pong workload ran nine interleaved pairs at 1,000 messages per second for 30,000 messages. All builds used core `7c971c82`, and the client process recorded USS.

| metric | effect of `-ocimfs=2000` | sign | p |
|---|---|---|---|
| **USS after connect** | **−18.41 MiB (−20.7 %)** | 9/9 | 0.004 |
| peak USS | −17.19 MiB (−15.6 %) | 9/9 | 0.004 |

A repeat at 4,000 messages per second measured a 21.5 MiB reduction across three pairs. A connect touches roughly a fifth of the module, including the large bodies affected by the flag. The eager compile covers the full module, so use its 4.2 MiB result for artifact comparisons and the USS table for the tested connect workload.

## Release checks

`bun run check:wasm-shape` caps the largest body at 110,000 bytes. `bun run check:size` checks package size. Removing the inlining cap can leave total package bytes almost unchanged and still produce a much larger function. The shape check catches that regression. Use `bun run measure:zone-peak` to inspect V8's compiler memory directly.
