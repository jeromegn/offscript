# Streaming preparation: Unicode without whole-file fallback

Started by merging `test262/trunk` at `92eb6800`. Streaming remains automatic for
scripts >=64 KiB; `FERROSCRIPT_STREAM_STATS` still gates diagnostics. No wire
format change; tiered cache identity remains v110.

## Change and cost

Production streaming now accepts non-ASCII source. Fragments retain byte offsets
while emitting; after headers and synthetic callbacks are linked, resolve the
final UTF-16 endpoints in source order. There is no per-fragment source scan,
source copy or persistent position index. ASCII skips endpoint allocation.
Unicode endpoint storage is 16 bytes per catalog function (about 241 KiB for
base's 15,452 functions), freed before static-name finalization. The older
standalone diagnostic scan/replay API retains its ASCII guard.

Synthetic strict-context directives have empty spans. Their known-safe template
text must never index application UTF-8: the former spans can split a four-byte
character and panic. Actual application directives retain normal validation.
Strictness still comes from the directive value and enclosing scope.

Closed statement facts are collected once and retained until their bounded
callback ends, replacing separate eligibility and collection walks. Declaration
validation is order independent; hoists retain source order. Rejected partial
flat shapes can still allocate temporary fact vectors. The existing 32-statement
and 128 KiB live-AST flush limits remain; one oversized statement can exceed
them. Reusable scratch still retires capacities over 2 MiB. No new caches/roots.

## Correctness

- Focused stream units: **19 passed, 3 ignored**.
- Ordinary execution: **4 cases passed**, two scripts at both compiler options.
- Encode-checked linked tiering at 2: **4 cases / 6 native compilations**, passing.
- Independent linking at inf: **4 cases / zero native compilations**, passing.
- Test262: **695/695 variants pass at both optimization settings** for
  `language/identifiers` and `built-ins/Function/prototype/toString`, with forced
  root streaming. Optimized record: `tests/test262-progress/4fa052cf…json`.
- Rebuilt optimized CLI: strict script, selected function and selected arrow
  after a four-byte prefix all pass with `fallback=none`.

`tests/js/tier0-stream-{,strict-}unicode.js` cover Unicode identifiers/keys,
BMP/supplementary prefix offsets, captures, mutation, property order and exact
function/arrow/method/class `toString()` text. The catalog test checks Unicode
endpoints against source code-unit counts; whole-file synthetic field callbacks
inherit root positions and cannot serve as that position oracle.

ECharts 4.5.0 streaming on/off yields identical version, API keys, exported
function-source digest and util.map results at threshold 2 with separate cold
script caches. Base, Unicode base and ECharts stream with `fallback=none`.

Only corrected filtered runs count. An RSS attempt with a relative cache path
included runtime compilation and was discarded. An unfiltered library run was
stopped after a misplaced wrapper filter. Production-LTO integration builds
exceeded the 4 GiB cap with four Cargo jobs; validation used the normal agent
profile with one job and kept that cap. No full corpus/checkpoint gate completed.

## Measurements

Receipts/frozen binaries: `target/mem-prep-next/`, including `binaries.sha256`.
Final instruction, RSS and head-to-head batches hold CPU 15's prescribed lock;
preliminary/repeated batches also used CPU 14 under its lock. Runtime/engine
caches are seeded with absolute paths; script units are cold. Probe uses the
system allocator; CLI uses jemalloc. Runtime compilation is excluded from RSS.

Measured builds use the agent test262 profile with crate opt-level=3, thin LTO,
16 codegen units and disabled debug assertions/overflow checks; package profile
overrides remain. Official main is frozen at `92eb6800`. It and the same-source
local baseline differ in build configuration, so cross-build instruction deltas
are not attributed to the patch. The exact build recipe is `cargo.sh` in receipts.

Controlled fact-only reuse: base **936.592 -> 934.488M instructions (-0.22%)**;
TypeScript **1406.277 -> 1403.378M (-0.21%)**, three-run medians. Complete-change
CLI ELF text grows **6,916 bytes (+0.010%)**. ASCII base/TypeScript linked Wasm
sizes remain exactly **285,282 / 355,904 bytes**.

Three-run Bowser preparation instruction medians, billions:

| Source | Official main | Branch | QuickJS-NG |
| --- | ---: | ---: | ---: |
| base | .919338 | .934207 | 1.587879 |
| TypeScript | 1.386311 | 1.402957 | 2.250810 |
| base + Unicode comment | .928356 | 1.036686 | 1.591146 |
| ECharts 4.5.0 | .255928 | .285797 | .405188 |

Same-build streaming off/on: base **.879760 -> .934122G (+6.18%)**;
TypeScript **1.333508 -> 1.402996G (+5.21%)**. The <=5% instruction target
remains open; base needs another approximately **10.4M** instructions removed.
Unicode's additional conversion/encoding/linking costs remain.

Five-run interleaved Unicode memory, least peak MiB / median process faults:

| Source | Local before: whole-file fallback | Branch |
| --- | ---: | ---: |
| base + Unicode comment | 69.82 / 16,665 | 62.91 / 10,699 (-35.8% faults) |
| ECharts 4.5.0 | 40.70 / 5,527 | 40.63 / 4,157 (-24.8% faults) |

ASCII base: main **58.77 MiB / 10,886 faults**, branch **61.17 / 10,725**.
TypeScript: **82.25 / 18,895 -> 83.30 / 18,911**. No small-script RSS benefit
is claimed. ECharts RSS improvement from the preliminary batch did not repeat.

Seven-run final standard head-to-head: wall seconds / least peak MiB / median
process faults. Use instruction/fault counts for stable comparisons; wall time
varied substantially between batches on this host.

| Source | Branch | QuickJS-NG |
| --- | --- | --- |
| base | .215 / 59.6 / 10,728 | .249 / 34.8 / 8,631 |
| TypeScript | .361 / 84.0 / 18,917 | .368 / 66.2 / 16,666 |
| page | .261 / 66.2 / 11,882 | .243 / 35.1 / 8,679 |

Same head-to-head harness with Unicode source paths, seven runs:

| Source | Branch | QuickJS-NG |
| --- | --- | --- |
| Unicode base | .201 / 63.5 / 10,699 | .254 / 34.9 / 8,630 |
| ECharts | .074 / 41.1 / 4,142 | .048 / 12.7 / 2,675 |

Repeated page: **.206 / 66.4 / 11,878** vs **.263 / 35.1 / 8,679**. Timing
lead changes direction; no durable page-time win is established. Three-classic
is an ASCII control (r164.1 with exports removed and strict context added); it
streams but shows no memory gain from the Unicode change.

## Handoff

Queue Test262: `language/identifiers`, `built-ins/Function/prototype/toString`.
Next: remove the remaining base instruction premium, then lexical/other-statement
fallbacks. Base's final process-fault gap to QuickJS is 2,097; the print(0) gap is
1,934, suggesting startup accounts for most of that gap. This is not a resident
memory attribution. Largest-statement syntax, output/catalogs, symbolic linking
and runtime/code memory remain costs. RSS/faults still exceed QuickJS.
