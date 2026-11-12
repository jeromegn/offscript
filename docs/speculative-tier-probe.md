# Speculative tier probe — 2026-11-12

**Decision.** Start a bounded feedback experiment for guarded **direct calls**, then small-callee inlining. Reuse the existing property fast paths. Do not start a general deoptimising tier yet: first specialise one Navier–Stokes loop with real resume semantics and measure compilation/code growth. This study supports incremental wins, not a general 5× speedup. The instruction-removal model below is 0.8–11% for the application workloads, 18% for Richards, 24% for DeltaBlue and 58% for Navier–Stokes; its assumptions are deliberately visible.

Current main already has guarded property slots, unit-local read/store entries, numeric locals, split numeric returns and element producers. “Every native operation is a generic helper” is therefore too strong at this revision. Measuring against a wholly boxed reference substantially exaggerates the incremental opportunity.

**Method and evidence.** Base `ea60795691db8cd58503025e62cf570f0f09be4c`, branch `agent/spec-probe`, Ryzen 9 7950X, release CLI, vendored Wasmtime/Cranelift, default generational collector. No feature, Test262 run, merge or push. All measurements stay in this worktree. Builds used `scripts/agent-cargo.sh rustc --release --locked --offline --features test262-cache --bin ferroscript`, under the host build lock and 24 GiB scope, in `target/release`. The script’s `build` route forces `--profile test262` and rejects a second profile; `rustc` routes through its documented Cargo wrapper, so the release command was explicitly locked/scoped. No script, wrapper setting or target-directory setting was changed.

The [diagnostic patch](speculative-tier-probe/diagnostic.patch) is an experiment only; runtime/compiler sources are unchanged in this commit. `FERROSCRIPT_SPEC_PROBE_DIR=DIR` enables its counters and exit dump. Census command: `FERROSCRIPT_TIER_THRESHOLD=inf ... run --tiered FILE`. Each workload/binary has a private mode-0700 cache; the first fresh-cache run is discarded. Tables use full `.n.js` history to classify a site, with `.0.js` event counts subtracted by function ID/bytecode offset. The page has no zero-run counterpart and is reported whole. Counts are executed bytecodes, not timings or native instruction attribution; native islands and builtin-internal work are outside the bytecode census.

Benchmarks use `systemd-run --user --scope -q -p MemoryMax=8G -p MemorySwapMax=0 -- timeout ...`, CPU 14. Compilation/semantic checks use 24 GiB scopes. Kernels have seven alternating N/0 pairs, N=64,000,000; workload native/tiered denominators have three pairs, warm deterministic tier-up for the latter. `uptime`: initial load 0.61/1.05/2.11; final kernel pass 1.16/2.79/3.05 → 1.37/2.38/2.87 (see run logs in scratch); real-function controlled pass 0.44 → 0.48 one-minute load. Counts/minima/medians, input SHA-256s and size rows are in [evidence.json](speculative-tier-probe/evidence.json), with [raw site dumps](speculative-tier-probe/counts/), [perf CSVs](speculative-tier-probe/perf-kernels.csv) and reproducible scripts alongside it. Earlier short runs with an array-storage mismatch and noisy setup subtraction were discarded.

Counters execute in Wasm handlers: PC-hashed site records, saturating four-target/shape sets plus “>4”, operand-pair masks, result-overflow counters, and taken backward edges; no per-operation host crossing. Named reads reuse the PC of their existing cache cell; the diagnostic prototype walk reads existing maps without materialising descriptors or invoking getters/proxy traps. Method reads are recovered by reaching definitions of the callee temporaries that feed explicit method calls, rather than treating every function-valued property as a call. Store fusion and constructor field-run batching are disabled only in the diagnostic, so their operations are counted. This is a forensic layout, not a proposed production feedback representation: 512 bytes/site plus a 256 KiB hash and four rooted targets/call-site, released with the Store. Actual linear bookkeeping ranges 1.19–105.06 MiB (page: 214,550 sites); target roots can retain captured graphs. Do not infer production runtime/memory overhead from this build. Production feedback should live in/refer directly to existing cache cells and be bounded to selected hot functions.

**Calls.** Percentages are weighted by executed calls. Identity means actual Function object identity; code identity uses the source descriptor (builtin code indices for native functions); this merges fresh closures at one source site and can conservatively split layout aliases. Sizes are encoded bytes, including embedded cache cells, excluding the 36-byte header and trailing call-site metadata. “Small” is ≤128 bytecode bytes, a screening threshold, not an inlining guarantee. JS p50/p90 omit targets with no bytecode. [evidence.json](speculative-tier-probe/evidence.json) also splits plain/method/new calls and gives the full ≤32/33–128/129–512/>512/no-bytecode histogram.

| workload | calls M | 1 / 2–4 / >4 identities % | 1 code % | small / mono % | JS bytes p50 / p90 |
| --- | --- | --- | --- | --- | --- |
| app-objects | 5.033 | 96.4/3.6/0.0 | 96.4 | 6.4 | 675 / 1310 |
| app-classes | 7.582 | 58.2/39.5/2.3 | 59.5 | 32.9 | 116 / 177 |
| app-functional | 14.301 | 49.1/0.0/50.9 | 60.2 | 24.2 | 92 / 122 |
| app-json | 3.412 | 100.0/0.0/0.0 | 100.0 | 0.1 | 381 / 381 |
| app-text | 5.605 | 100.0/0.0/0.0 | 100.0 | 18.8 | 92 / 92 |
| app-vdom | 7.733 | 89.3/0.8/9.8 | 99.2 | 3.1 | 505 / 1370 |
| app-mapset | 7.502 | 93.5/0.0/6.5 | 100.0 | 1.3 | 520 / 701 |
| tooling-acorn | 13.330 | 98.5/1.4/0.1 | 99.9 | 16.1 | 297 / 1277 |
| tooling-prettier | 14.512 | 92.4/4.2/3.4 | 97.4 | 10.2 | 294 / 858 |
| zoo-richards | 12.151 | 83.8/16.2/0.0 | 83.8 | 22.9 | 130 / 352 |
| zoo-raytrace | 6.767 | 96.9/3.1/0.0 | 96.9 | 31.2 | 253 / 445 |
| zoo-deltablue | 23.546 | 83.4/16.6/0.0 | 83.4 | 67.7 | 92 / 175 |
| zoo-navier-stokes | 0.002 | 52.7/47.3/0.0 | 100.0 | 11.9 | 1819 / 1819 |
| page | 0.002 | 97.3/0.0/2.7 | 98.4 | 43.2 | 70 / 483 |

**Named properties.** Each cell is `1 shape / 2–4 / >4 / unavailable`, percentages of all executions at those sites. A site with any dictionary/unshaped observation is unavailable, not monomorphic. Array/string virtual `length` is an own hit but has no compact receiver shape. Prototype depths below are per executed read, independently of site cardinality. Method columns refer to ordinary named method reads; computed reads are in the element table. Literal definitions and `super` bases are retained separately in the evidence; private brands are not ordinary property shapes. `super` feedback describes the lookup base (HomeObject’s prototype), not the eventual `this` receiver.

| workload | read/write/define M | read 1/2–4/>4/? % | write 1/2–4/>4/? % | method read 1/2–4/>4/? % | own / depth1 / depth2+ % |
| --- | --- | --- | --- | --- | --- |
| app-objects | 11.572/0.228/2.327 | 15.0/8.8/31.1/45.1 | 80.3/19.7/0.0/0.0 | 11.5/7.3/0.0/81.2 | 67.4/10.4/14.3 |
| app-classes | 27.726/2.126/0.249 | 73.4/11.8/0.0/14.8 | 91.5/8.5/0.0/0.0 | 52.3/43.5/0.0/4.1 | 83.4/9.0/7.6 |
| app-functional | 21.880/0.000/1.494 | 66.3/0.5/0.1/33.1 | 80.0/0.0/0.0/20.0 | 43.4/0.0/0.0/56.6 | 84.3/15.2/0.5 |
| app-json | 3.660/0.072/0.049 | 16.0/11.8/0.0/72.2 | 100.0/0.0/0.0/0.0 | 2.5/0.0/0.0/97.5 | 60.8/39.2/0.0 |
| app-text | 6.098/0.209/0.042 | 21.3/0.0/0.0/78.7 | 100.0/0.0/0.0/0.0 | 23.3/0.0/0.0/76.7 | 43.2/56.8/0.0 |
| app-vdom | 24.470/1.603/3.714 | 62.5/3.4/1.2/33.0 | 99.9/0.1/0.0/0.0 | 15.5/0.0/0.0/84.5 | 91.7/7.3/1.0 |
| app-mapset | 12.929/0.400/0.060 | 73.4/0.0/0.0/26.6 | 100.0/0.0/0.0/0.0 | 82.8/0.0/0.0/17.2 | 44.9/55.1/0.0 |
| tooling-acorn | 41.606/7.435/0.029 | 70.6/4.6/2.3/22.5 | 96.5/0.0/3.5/0.0 | 63.6/0.0/0.0/36.4 | 77.0/22.3/0.1 |
| tooling-prettier | 24.723/1.523/1.218 | 48.4/2.7/7.2/41.6 | 89.7/0.3/3.4/6.6 | 27.4/0.0/0.0/72.6 | 62.0/21.5/9.9 |
| zoo-richards | 60.563/15.206/0.000 | 96.7/3.3/0.0/0.0 | 100.0/0.0/0.0/0.0 | 83.8/16.2/0.0/0.0 | 80.0/20.0/0.0 |
| zoo-raytrace | 29.191/7.068/0.000 | 85.6/5.9/0.0/8.4 | 98.4/1.6/0.0/0.0 | 53.7/4.4/0.0/41.9 | 80.7/12.3/0.1 |
| zoo-deltablue | 66.773/4.468/0.000 | 69.1/22.9/0.0/8.0 | 91.9/8.1/0.0/0.0 | 76.1/18.0/0.0/5.9 | 66.2/24.5/9.2 |
| zoo-navier-stokes | 0.001/0.000/0.000 | 87.3/0.0/0.0/12.7 | 67.5/0.0/0.0/32.5 | 96.5/0.0/0.0/3.5 | 98.9/1.1/0.0 |
| page | 0.005/0.002/0.004 | 44.2/0.2/0.0/55.6 | 72.8/0.0/0.0/27.2 | 11.9/0.0/0.0/88.1 | 85.5/10.0/3.6 |

Remaining read percentages are missing or opaque/lazy hits; counts for each exact depth 0–4, ≥5, missing and opaque are in the evidence. A compact monomorphic shape is not enough for an inline data load: eligibility additionally requires an ordinary receiver, an own data slot, and writable attributes for stores. Constructor additions, literal definitions, dictionary and inherited reads get no stage-1 saving in the estimate.

| workload | super reads | base 1/2–4/>4/? % |
| --- | --- | --- |
| app-classes | 1774900 | 100.0/0.0/0.0/0.0 |
| tooling-prettier | 76182 | 100.0/0.0/0.0/0.0 |

**Indexed elements.** R/W are millions. Kind percentages are array / typed-array-or-view / string / ordinary-object; function/other remainder is in the CSV. `uint index` is an integral Number in [0, 2³²−1); numeric strings stay in the string-index column. The complete receiver-kind × index-type table for both reads and writes is [elements.csv](speculative-tier-probe/elements.csv), including other numbers, strings and other keys. These are interpreter representations; native lowering can choose numeric backing for the same JS array.

| workload | R / W M | R kinds % | W kinds % | uint index R / W % |
| --- | --- | --- | --- | --- |
| app-objects | 5.130 / 1.275 | 73.1/0.0/0.0/26.9 | 8.1/0.0/0.0/91.9 | 69.5/8.6 |
| app-classes | 7.986 / 0.154 | 92.1/0.0/0.0/7.9 | 0.0/0.0/0.0/100.0 | 92.1/0.0 |
| app-functional | 6.300 / 0.216 | 90.0/0.0/0.0/10.0 | 0.0/0.0/0.0/100.0 | 91.6/7.4 |
| app-json | 1.526 / 0.047 | 24.3/0.0/0.0/75.7 | 0.0/0.0/0.0/100.0 | 24.3/0.0 |
| app-text | 1.683 / 0.412 | 74.8/0.0/0.0/25.2 | 0.0/0.0/0.0/100.0 | 74.8/0.0 |
| app-vdom | 6.373 / 0.544 | 71.4/0.0/0.0/28.6 | 88.6/0.0/0.0/11.4 | 71.4/88.6 |
| app-mapset | 8.535 / 1.182 | 87.1/0.0/0.0/12.9 | 32.3/0.0/0.0/67.7 | 86.4/32.3 |
| tooling-acorn | 0.903 / 0.134 | 76.6/0.0/0.0/23.4 | 97.5/0.0/0.0/2.5 | 76.6/97.5 |
| tooling-prettier | 2.574 / 0.132 | 88.0/0.0/0.5/11.5 | 7.9/54.2/0.0/37.9 | 86.6/62.1 |
| zoo-richards | 1.276 / 0.283 | 100.0/0.0/0.0/0.0 | 100.0/0.0/0.0/0.0 | 100.0/100.0 |
| zoo-raytrace | 0.346 / 0.000 | 99.9/0.0/0.0/0.1 | 0.0/0.0/0.0/100.0 | 99.9/0.0 |
| zoo-deltablue | 3.024 / 0.041 | 100.0/0.0/0.0/0.0 | 100.0/0.0/0.0/0.0 | 100.0/100.0 |
| zoo-navier-stokes | 51.417 / 15.212 | 100.0/0.0/0.0/0.0 | 100.0/0.0/0.0/0.0 | 100.0/100.0 |
| page | 0.001 / 0.002 | 42.6/4.1/0.0/41.4 | 84.0/0.0/0.0/13.7 | 47.2/90.3 |

**Operators.** SI is a finite integral Number in signed 31-bit range [−2³⁰,2³⁰−1], excluding −0; “number” means number-only sites that are not SI-only. Mixed includes strings, booleans, objects, BigInts, etc. Comparisons, bitwise, updates, coercions and folded `|0`/`>>>0` are included. Overflow counters count results equal to their f64 truncation and outside signed 31/32-bit ranges (thus including ±Infinity, excluding NaN), before a later operation; they are representation-range failures, not measured bailout rates. SI-only operands do not guarantee an integral result (division) or preserve −0. The 831 SI-only range failures in Prettier are literal `1/0` Infinity sites; no finite SI-only result overflow was observed. The pair set of every site (SI/other-number/string/other on each side), and overflow by site class, is retained in the raw records/evidence.

| workload | ops M | SI / number / mixed % | result outside 31 / 32 counts |
| --- | --- | --- | --- |
| app-objects | 18.630 | 75.9/1.9/22.3 | 221,130 / 87,690 |
| app-classes | 24.212 | 72.0/19.2/8.7 | 99,050 / 45,750 |
| app-functional | 23.861 | 55.7/20.4/23.9 | 2,005,240 / 795,440 |
| app-json | 12.957 | 20.3/11.5/68.2 | 6,055 / 2,443 |
| app-text | 17.420 | 83.0/12.2/4.8 | 1,316,460 / 526,968 |
| app-vdom | 21.206 | 54.4/0.6/45.1 | 58,354 / 26,949 |
| app-mapset | 13.061 | 85.2/0.4/14.4 | 33,960 / 14,120 |
| tooling-acorn | 25.512 | 80.2/5.1/14.6 | 647,546 / 1 |
| tooling-prettier | 28.207 | 52.9/0.3/46.8 | 41,978 / 832 |
| zoo-richards | 28.971 | 65.6/0.0/34.4 | 0 / 0 |
| zoo-raytrace | 10.625 | 9.8/87.4/2.9 | 0 / 0 |
| zoo-deltablue | 15.683 | 95.2/0.0/4.8 | 0 / 0 |
| zoo-navier-stokes | 187.915 | 56.1/43.9/0.0 | 0 / 0 |
| page | 0.017 | 64.9/30.5/4.7 | 1,345 / 1 |

**Concentration.** Shares of executed bytecodes; loops are taken backward edges, not wall time. A final failed condition is not an iteration, and a do/while’s first iteration can lack a backedge. Concentration is not CPU attribution: a giant one-shot page root is not a profitable tier-up candidate merely because it executes many distinct bytecodes. The complete hottest-20 loop vector, function IDs and PCs is [loops.csv](speculative-tier-probe/loops.csv).

| workload | hottest 1 / 5 / 20 / 100 functions % | top loops found | top-20 backedges M | top-20 bytecode KiB |
| --- | --- | --- | --- | --- |
| app-objects | 40.4 / 90.9 / 100.0 / 100.0 | 19 | 2.8 | 13.4 |
| app-classes | 23.8 / 66.0 / 90.9 / 100.0 | 20 | 6.3 | 11.1 |
| app-functional | 33.0 / 60.7 / 86.0 / 100.0 | 5 | 2.5 | 11.4 |
| app-json | 43.1 / 99.6 / 100.0 / 100.0 | 7 | 1.4 | 12.2 |
| app-text | 43.0 / 94.5 / 100.0 / 100.0 | 16 | 2.9 | 15.7 |
| app-vdom | 15.9 / 66.6 / 97.2 / 100.0 | 20 | 3.4 | 15.0 |
| app-mapset | 48.7 / 79.8 / 99.3 / 100.0 | 20 | 2.7 | 16.6 |
| tooling-acorn | 13.3 / 34.4 / 69.4 / 98.9 | 20 | 2.9 | 17.4 |
| tooling-prettier | 8.5 / 30.5 / 58.8 / 89.4 | 20 | 2.3 | 57.2 |
| zoo-richards | 24.5 / 70.1 / 100.0 / 100.0 | 6 | 3.5 | 5.9 |
| zoo-raytrace | 13.1 / 52.0 / 96.8 / 100.0 | 8 | 0.4 | 15.6 |
| zoo-deltablue | 20.0 / 52.6 / 91.5 / 100.0 | 20 | 3.4 | 9.2 |
| zoo-navier-stokes | 71.9 / 98.2 / 100.0 / 100.0 | 20 | 13.4 | 8.9 |
| page | 81.1 / 92.3 / 96.5 / 99.5 | 18 | 0.0 | 911.9 |

**Kernel ceiling under this runtime.** Hand-written Wasm functions were inserted into a linked native unit *after* Ferroscript’s normal passes; they import the real runtime, use real Object/PropertyMap/PropertyShape/Array layouts, and run with the CLI engine configuration. Fixture creation is a separate export, outside the loop. The “current” counter/sum invoke normally compiled JS bodies; boxed rows are helper references, not claims about current compiler output. Values and outputs match across each family. Numbers below are N−0 per iteration including loop/checksum scaffolding; compare equivalent rows, not unrelated scaffolds. Instructions are min/median, cycles min/median; seven alternating pairs. Arithmetic overflow tails to a generic resume kernel; `|0` addition deliberately wraps i32. Arrays guard representation, properties, bounds and holes, support both cell/numeric storage, and use the existing read helper on a failed operation guard. The measured plain-array fixture uses cell backing and dense capacity. A general array lowering also needs a backing-capacity/sparse-array check; element eligibility in the estimate assumes dense own hits.

| kernel | instructions min / median | cycles min / median |
| --- | --- | --- |
| empty | 9.00 / 9.00 | 2.98 / 3.00 |
| read_helper | 85.00 / 85.00 | 15.02 / 15.03 |
| read_current | 61.00 / 61.00 | 12.05 / 12.07 |
| read_inline | 54.00 / 54.00 | 11.99 / 11.99 |
| write_helper | 116.00 / 116.00 | 22.01 / 22.03 |
| write_current | 85.00 / 85.00 | 16.00 / 16.01 |
| write_inline | 71.00 / 71.00 | 12.12 / 12.14 |
| method_generic | 292.00 / 292.00 | 58.67 / 58.80 |
| method_direct | 229.00 / 229.00 | 41.31 / 41.33 |
| method_inlined | 157.00 / 157.00 | 28.91 / 28.92 |
| counter_boxed | 91.00 / 91.00 | 19.01 / 19.04 |
| counter_i32 | 13.00 / 13.00 | 1.98 / 1.99 |
| counter_f64 | 5.00 / 5.00 | 2.99 / 2.99 |
| element_current | 153.00 / 153.00 | 30.03 / 30.04 |
| element_inline | 45.00 / 45.00 | 11.98 / 11.99 |
| sum_boxed | 337.02 / 337.02 | 66.31 / 66.41 |
| sum_i32 | 57.00 / 57.00 | 9.99 / 9.99 |
| sum_f64 | 40.00 / 40.00 | 12.00 / 12.01 |
| counter_current | 28.00 / 28.00 | 12.92 / 13.00 |
| sum_current | 156.00 / 156.00 | 33.45 / 33.48 |

Own read: Object and PropertyMap are canonically the same GC struct. The inline sequence is receiver `ref.test`/`ref.cast` (or one `br_on_cast`), reject non-null `Object.value`, load non-null `PropertyMap.shape`, compare immutable `PropertyShape.id` with the recorded ID, then `struct.get PropertyMap.values; i32.const slot; array.get PropertyValuesArray`. The kernel compares id+1 because the existing cell reserves zero. A compilation constant can compare raw ID and drop that add. A proven own data site needs shape ID + slot (8 bytes) and the compile-time attribute proof; keep the existing name/site for fallback. Store needs the writable proof too. Existing unit entries in `src/lookups.rs` already implement most of this. The measured incremental read saving is only 7 instructions; write is 14. A receiver shape alone cannot justify a prototype load.

Method kernels load the live callee, compare identity, then call the exact compiled scalar body with its actual scope and arguments; its normal budget/entry checks remain. Hand inlining replaces the known numeric body. Its extra 72-instruction saving is an upper bound: virtual frames, depth checks and observable stack behavior still need preservation. Unboxed i32 removes allocation and generic conversion; f64 counter is 5 instructions/~3 cycles. The guarded f64 array sum still carries slow-call/spill costs (~12 cycles despite 40 instructions); instruction savings do not automatically become proportional cycle savings.

**Real hot function.** Richards’ hottest bytecode body is `Scheduler.schedule` (24.50% of bytecodes, 3,201,300 backedges). [Hand specialisation](speculative-tier-probe/richards-specialised.wat) replaces its eight own reads and four existing-slot stores; the two shape IDs are calibrated once per Store after checking the observed slots/attributes, then guarded per operation, with existing helpers on misses. Method/call code is unchanged. Richards’ `ok:1` digest matches generic, specialised and forced-all-guards-miss runs. Seven alternating 300-run/0-run pairs:

| Richards whole workload | instructions min / median G | cycles min / median G |
| --- | --- | --- |
| original | 6.8235 / 6.8235 | 1.7481 / 1.7565 |
| special | 6.6411 / 6.6411 | 1.6716 / 1.6811 |

This removes **2.67% instructions and 4.29% median cycles**, with native body 4,257 → 3,359 bytes; it supports a small incremental property opportunity, not the generic-helper-to-inline gap. This is a hand-edited whole native unit, not a shipped tier-up implementation. Both baseline and specialisation are WAT round-trips: their native size rows differ only in `schedule`. Comparing directly with the original encoded unit changed four unrelated functions, so that preliminary comparison was discarded. WAT dumps omit large data, so the scripts restore the original passive data section before execution.

**Combined estimate, not a prediction.** Denominator is warm deterministic `run --tiered`, N−0 instructions (page whole). Stage 1: eligible own-data, compact monomorphic reads ×7 + eligible writable existing-slot writes ×14. Stage 2: monomorphic bytecode-backed ordinary calls ×63; upper end also adds ×72 for callees with ≤128 bytecode bytes. Constructors and native/builtin targets get zero benefit. This avoids double-counting the method lookup in stage 1. Stage 3 selects the hottest 20 syntactic loops: SI-only operators ×5, other number-only ×7.67, plus numeric-index plain-array reads ×74 ×the loop’s numeric-only operator share. The operator costs come from current compiled counter versus i32/f64, divided over its three numeric operations. The element residual is (current compiled sum − guarded i32 sum) − five operator savings = 74, below the standalone element saving of 108. Numeric/element correlation is assumed at workload level; no array-write saving is assigned. These coefficients are a workload-transfer assumption, not per-site native attribution. The model assumes selected code reaches the specialised tier; current lack of OSR and one-shot loops can prevent that. The fixture’s inlined arithmetic uses known small numeric arguments; this is also an upper-bound assumption when transferring that saving to arbitrary small callees. Inlining changes opportunities, so stage sums are illustrative; guards, aliases, compile/feedback costs, cold functions, miss rates and code-growth limits can reduce them. Counts already served by syntactic numeric lowering are why the 91→13 boxed-counter gap is not used.

| workload | tiered instructions G | stage 1 % | stage 2 direct–inline % | stage 3 % | sum direct–inline % |
| --- | --- | --- | --- | --- | --- |
| app-objects | 9.5 | 0.1 | 1.3–1.5 | 3.1 | 4.5–4.7 |
| app-classes | 9.5 | 1.7 | 1.8–2.9 | 6.4 | 9.8–10.9 |
| app-functional | 14.1 | 0.7 | 0.8–1.7 | 2.2 | 3.8–4.6 |
| app-json | 14.8 | 0.0 | 0.5–0.5 | 0.3 | 0.8–0.8 |
| app-text | 7.8 | 0.2 | 0.9–1.8 | 1.9 | 3.0–3.9 |
| app-vdom | 8.1 | 1.5 | 3.2–3.4 | 3.4 | 8.0–8.2 |
| app-mapset | 8.4 | 0.4 | 0.5–0.6 | 4.7 | 5.6–5.6 |
| tooling-acorn | 11.5 | 1.9 | 3.7–4.7 | 0.8 | 6.4–7.4 |
| tooling-prettier | 14.8 | 0.5 | 2.4–3.1 | 0.5 | 3.4–4.1 |
| zoo-richards | 7.4 | 7.4 | 8.6–10.9 | 0.1 | 16.2–18.4 |
| zoo-raytrace | 7.2 | 2.3 | 2.0–2.0 | 0.4 | 4.6–4.7 |
| zoo-deltablue | 9.9 | 2.5 | 11.6–21.1 | 0.4 | 14.5–24.0 |
| zoo-navier-stokes | 8.5 | 0.0 | 0.0–0.0 | 58.2 | 58.3–58.3 |
| page | 0.1 | 0.0 | 0.0–0.1 | 0.1 | 0.1–0.2 |

**Compiler interface and failure design.** Today `TierUpRequest` (`src/dynamic/background.rs`) carries a ticket, Variant/options, `LazyRequest`, selected IDs/batches and cache identity. `LazyRequest` carries immutable `Arc<Program>`, namespace base, batch, canonical names/name key, data start and code-table length. Lazy Function descriptors carry source spans, strictness, arity, free-binding placement and batch; no site type feedback. Snapshot bounded feedback on the Store thread when a batch is drained, attach an immutable per-function/site table to the request, and release it after compile/install. Properties/operators need stable source site IDs or a bytecode→AST-site map: current bytecode PCs alone do not survive re-lowering. The interpreter trampoline index alone cannot identify a JS target; many bodies share it. Worker requests must not contain Store GC roots; call roots/guard data stay Store-owned and installation resolves portable descriptors/code indices. Persisted native-cache identity must include/revalidate specialisation assumptions; raw shape IDs and Function identities are Store-local.

For cross-operation speculation, keep a generic resume copy and tail-call it with live state. Source/bytecode liveness: Richards `schedule` loop needs only live `this` (plus environment/control/budget state); its WorkerTask data loop needs `this`, `packet`, `i` (3). Navier–Stokes `lin_solve`: copy inner loop carries `b,x,x0,j,currentRow,i` (6); solve inner loop carries `b,x,x0,a,invC,k,j,lastRow,currentRow,nextRow,lastX,i` (12). At its enclosing j/k heads that falls to 7/6. `c` is dead after `invC`; width/height/rowSize/iterations/set_bnd remain reachable through one captured environment. These are source live values at heads, not the frame’s 20 allocated registers or all native temporaries.

Size-only prototype: [generic Richards resume copy](speculative-tier-probe/richards-resume.wat) takes `scope,this,resume,budget`, skips the initial list assignment on loop-head entry, and reuses the incoming call budget. It validates/compiles; deopt installation/execution is not implemented. Copy plus dispatch is 425 Wasm body bytes / 4,171 native bytes; identical copy without dispatch is 419 / 4,097, so this one-head dispatch adds 6 / 74 bytes. A separate fast+generic pair is roughly 3,359+4,171=7,530 native bytes versus original 4,257 (+77% for that function). Current generic Navier `lin_solve` is 988 Wasm / 7,168 native bytes: budget at least another ~7 KiB plus dispatch/parameter moves, not just a few guard instructions. Its multi-head/12-value resume copy was not constructed. Wasmtime’s Tail convention has four state registers after vmctx (see `docs/interpreter-threaded-dispatch.md`); 12 values plus environment/resume means 10 stack-passed values (11 if the budget is a separate argument), on failure only. Loop-head-only bailout is safe only if all failing cross-operation guards precede iteration effects, or the remainder is completed generically before the next head; replaying earlier stores/getters/calls is wrong.

Invalidation: own immutable shape + data/attribute proof protects slots; shape transitions/deletion/materialisation fail that guard. A prototype gaining a shadowing property does **not** necessarily change the receiver shape. Guard prototype identity and intermediate absence/holder shape, or reuse the existing watched-chain machinery (`fs_watch_epoch`, first-prototype identity, holder/slot), whose watched mutations bump the epoch and disable on exhaustion. A same-shape value write can reassign a callee, so test the actual Function captured by the JS read; do not reread a method after argument evaluation. Direct calls must preserve bound/arrow/sloppy receivers and exception/budget protocol. Code-identity guards can share bodies across fresh closures only while using each callee’s live scope/realm/protocol. Captured variables mutated by calls need coherence with their Scope slots; type feedback is an observation, not a lifetime guarantee.

**What would make it not worth it.** Abandon/bound the next stage if guarded direct-call savings disappear after frame semantics, feedback and compilation costs; if realistic input histories are polymorphic or guards churn; or if code/cache growth and regalloc spills erase the native win. JSON/text/Map/Set remain dominated by builtin work and the cold page has almost no opportunity. These traces do not measure production feedback overhead, general deoptimisation, guard-failure latency, broad input diversity or compilation/GC/RSS changes of a real optimiser. Checks completed: 41 successful census runs; checked i32-overflow tail-resume and numeric-array backing; all 13 workload digests and page output match release; exact monomorphic/polymorphic/prototype/SI/overflow fixtures; 280 measured kernel outputs; real-function success and forced-miss checks; protected-path check. No Test262 or performance gate was run, because no engine change is committed.


---

Raw evidence files over 150 KiB that this note links to (full result sets, per-workload counts, compressed logs) are not on `main`, to keep the repository small. They are on branch `agent/direct-calls` at commit `6169c379`.
