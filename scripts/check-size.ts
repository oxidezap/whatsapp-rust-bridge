/**
 * Size gate: fails when the published package grows past its budget.
 *
 * Nothing measured the artifact, so it drifted quietly — 7,027,606 bytes
 * unpacked at 0.6.3, 7,099,879 at 0.6.4, 7,133,345 at 0.6.5. Each step was
 * small enough to pass unnoticed in review, which is exactly the growth a
 * number in a file catches and a reviewer does not.
 *
 * This is a budget, not a limit. Going over is a prompt to look at the largest
 * entries below and decide, then either trim or raise the constant in the same
 * commit that earned the bytes.
 */
import { packedContents } from "./pack";

// SDK pin 8b58ebaa measures 8,773,254 bytes in CI run 44201922025.
// CI run 44204626051 measures 8,773,651 bytes with main merged.
// The Node writer cache adds 342 bytes to the same shared JS build.
// The Node reader adds 1,160 bytes to the shared JS and declarations.
// The protobuf runtime saves 15,706 bytes in a paired build, preserving the existing headroom.
// SDK pin e5d59d2 measures 8,782,285 bytes in CI run 48067727132.
// Enabling voip-control, so CallEndedElsewhere/MissedCall actually dispatch,
// compiles the core call registry into the wasm and measures 8,993,096 bytes
// in CI run 48091738661 (12 bytes over the local measurement). The budget
// carries 64 KiB of headroom over that measurement: two builds of an
// unchanged tree differ by tens of kilobytes (see release.yml, #62), and
// this gate runs in CI and again in release/publish, so an exact-measurement
// budget fails on rebuild variance alone. 64 KiB covers that variance while
// staying under 0.75% of the package, so real growth still trips it.
// SDK pin f94f5012 measures 9,019,154 bytes locally (wasm 6,937,536).
// SDK pin f8ec5acd measures 9,447,126 bytes locally (wasm 7,356,528),
// a WASM increase of 418,992 bytes across the SDK update. The budget
// keeps the same 65,536 bytes of headroom for rebuild variance above
// the measured package size.
// SDK pin 9fdc1c9 measures 10,197,270 bytes unpacked in CI run
// 50406910834. The budget keeps the same 65,536 bytes of headroom above
// that measurement.
// The scheduled prepare/publish split measures 10,268,624 bytes unpacked
// in CI run 50501053811. The budget keeps the same 65,536 bytes of
// headroom above that measurement.
// Chat themes measure 10,357,447 bytes unpacked in CI run 50588531400.
// The budget keeps the same 65,536 bytes of headroom above that
// measurement.
const MAX_UNPACKED_BYTES = 10_422_983;

const { files, unpackedSize: total } = packedContents();

const mb = (bytes: number) => `${(bytes / 1_000_000).toFixed(2)} MB`;

// Without a build, `npm pack` still succeeds — it ships the always-included
// metadata and nothing else, and a near-zero total would clear the budget by
// the whole budget. A gate that reports 7.5 MB of headroom because it measured
// no package is worse than no gate, so require what has to be there.
const REQUIRED = ["dist/index.js", "dist/whatsapp_rust_bridge_bg.wasm"];
const missing = REQUIRED.filter((path) => !files.some((f) => f.path === path));
if (missing.length > 0) {
  console.error(
    `check-size: nothing to measure — ${missing.join(", ")} absent from the tarball.\n` +
      `check-size: run 'bun run build' first.`
  );
  process.exit(1);
}

for (const file of [...files].sort((a, b) => b.size - a.size).slice(0, 5)) {
  console.log(`check-size:   ${mb(file.size).padStart(8)}  ${file.path}`);
}

if (total > MAX_UNPACKED_BYTES) {
  console.error(
    `check-size: ${mb(total)} (${total} bytes) unpacked, over the ${mb(MAX_UNPACKED_BYTES)} budget ` +
      `by ${mb(total - MAX_UNPACKED_BYTES)}.\n` +
      `check-size: trim it, or raise MAX_UNPACKED_BYTES in scripts/check-size.ts ` +
      `in the commit that spends the bytes.`
  );
  // A dev build skips wasm-opt and lands around 40 MB, so it fails this by a
  // margin no real change produces. Say so rather than let someone go hunting.
  if (total > MAX_UNPACKED_BYTES * 3) {
    console.error(`check-size: that margin usually means a --dev wasm; measure a 'bun run build'.`);
  }
  process.exit(1);
}

console.log(
  `check-size: ${mb(total)} (${total} bytes) unpacked across ${files.length} files, ` +
    `${mb(MAX_UNPACKED_BYTES - total)} under budget`
);
