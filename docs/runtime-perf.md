# Runtime performance lane

Four helper changes reduce the native release matrix **279.497 -> 275.243G instructions (-1.52%)**.
All six instruction-gate workloads improve; native text falls 49,152 bytes (-0.57%),
8,638,464 -> 8,589,312. Raw runtime Wasm falls 72 bytes. No RSS win is established.

| Commit | Change | Measured evidence |
| --- | --- | --- |
| 6cf7fc44 | signed saturation for the 0..255 Number pool index | helper 420 -> 373 native bytes |
| 8cea1e05 | scope identity before global null guards | repeated Mandreel -1.57%; helper 389 -> 361 bytes |
| 81645693 | skip ToInt32 of numeric OR’s zero RHS | repeated zlib -0.23%; no extra native text pages |
| 590ab844 | use IEEE ordering after the NaN check | helper 288 -> 87 native bytes |

## Reproduction

`scripts/runtime-loop.sh --label NAME`: build runtime-loop, emit native inspection artifacts, prime the private runtime/unit caches untimed, then measure.
`agent-cargo.sh rustc` retains build slots/limits; the protected wrapper pins `build` to test262. Compiler environment unchanged.
Cold build 3m52s; helper rebuilds 62–103s; final matrices about one minute (shared host).
CPUs 20–29: parallel perf stat instructions:u, 997-Hz sampling with actual periods,
eight-page buffers and local perf maps. Native inspection is read-only.
Runtime, 20 unit Wasm files and 38 unit native text sections match release byte for byte.
Main 53bb104e and both candidates use identical private-cache priming; no distribution environment is enabled.
`target/runtime-loop-work/private-{before,final}/` hold final counters; native-* hold code artifacts. Superseded caches were pruned.

## Current top 50 (allocation width scan, 20 workloads)

Self instructions are sampling estimates; calls/instructions per call need separate
instrumentation and remain N/A. Exact current deltas: [runtime-alloc.md](runtime-alloc.md).

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 9.02% | 21,466,518,746 | N/A | N/A |
| fs_get_numeric_index | 5.78% | 13,756,747,990 | N/A | N/A |
| get_variable | 5.07% | 12,073,141,927 | N/A | N/A |
| fs_typedarray_get_f64_fast | 4.66% | 11,094,508,615 | N/A | N/A |
| fs_bit_or | 4.17% | 9,920,772,183 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.24% | 7,697,066,681 | N/A | N/A |
| get_property_or_array_value | 2.88% | 6,843,812,768 | N/A | N/A |
| fs_box_number | 2.87% | 6,839,397,567 | N/A | N/A |
| fs_read_named_property_at | 2.72% | 6,475,839,659 | N/A | N/A |
| fs_set_numeric_index | 2.15% | 5,115,806,198 | N/A | N/A |
| fs_call_scalar_split | 1.99% | 4,727,038,080 | N/A | N/A |
| fs_set_numeric_number | 1.76% | 4,185,023,584 | N/A | N/A |
| add | 1.43% | 3,413,464,823 | N/A | N/A |
| fs_element_split_index | 1.38% | 3,285,739,936 | N/A | N/A |
| cast_ref_to_i32_bool | 1.25% | 2,980,231,600 | N/A | N/A |
| fs_pair_add_rn_split | 1.08% | 2,563,494,674 | N/A | N/A |
| set_property_value_at | 0.99% | 2,361,296,796 | N/A | N/A |
| fs_pair_add_ns_split | 0.78% | 1,860,884,390 | N/A | N/A |
| fs_bit_ushr | 0.72% | 1,719,726,309 | N/A | N/A |
| fs_bit_shl | 0.68% | 1,619,815,303 | N/A | N/A |
| fs_property_split_at | 0.59% | 1,412,853,602 | N/A | N/A |
| fs_read_method_at | 0.59% | 1,402,964,278 | N/A | N/A |
| set_property_or_array_value | 0.56% | 1,341,732,796 | N/A | N/A |
| fs_lazy_value | 0.52% | 1,243,412,712 | N/A | N/A |
| fs_pair_local_box | 0.45% | 1,062,778,692 | N/A | N/A |
| fs_call_scalar0 | 0.44% | 1,050,262,349 | N/A | N/A |
| fs_pair_add_ln_split | 0.44% | 1,045,053,927 | N/A | N/A |
| fs_string_write | 0.42% | 1,004,551,040 | N/A | N/A |
| fs_is_uint8array | 0.42% | 991,916,230 | N/A | N/A |
| loose_equal | 0.40% | 962,234,640 | N/A | N/A |
| fs_pair_add_rr_split | 0.38% | 908,053,684 | N/A | N/A |
| is_null_or_undefined | 0.37% | 881,016,642 | N/A | N/A |
| IsLessThan | 0.37% | 874,452,105 | N/A | N/A |
| fs_lazy_box | 0.32% | 754,176,289 | N/A | N/A |
| set_property_value_miss | 0.31% | 743,464,366 | N/A | N/A |
| fs_bit_and | 0.29% | 686,666,673 | N/A | N/A |
| ToPrimitive | 0.28% | 664,893,116 | N/A | N/A |
| fs_call_scalar1 | 0.28% | 656,563,339 | N/A | N/A |
| fs_bitwise | 0.25% | 605,941,517 | N/A | N/A |
| fs_read_named_property_miss | 0.23% | 556,766,573 | N/A | N/A |
| fs_pair_add_nr_split | 0.23% | 545,356,999 | N/A | N/A |
| ToNumber | 0.23% | 540,460,125 | N/A | N/A |
| fs_call_scalar3 | 0.20% | 487,244,706 | N/A | N/A |
| fs_get_property_value_walk | 0.20% | 477,183,245 | N/A | N/A |
| fs_compact_append | 0.19% | 454,331,027 | N/A | N/A |
| sub | 0.19% | 446,428,707 | N/A | N/A |
| fs_pair_add_se_split | 0.18% | 422,487,055 | N/A | N/A |
| is_primitive | 0.17% | 408,089,572 | N/A | N/A |
| fs_call_scalar2 | 0.17% | 400,134,473 | N/A | N/A |
| ToNumeric | 0.17% | 393,838,427 | N/A | N/A |

## Fixed-work matrix (numbers batch, historical)

Whole-process instructions, runtime/units primed; Before -> Final isolates this batch.
Main 53bb includes newer lane changes. PLB inputs: 10/10000/100. Page: five-run warm medians (bimodal 339/344M).

| Workload | Before G | Final G | Change | Main 53bb G |
| --- | ---: | ---: | ---: | ---: |
| box2d | 1.9583 | 1.9405 | -0.91% | 1.9580 |
| code-load | 5.2278 | 5.2279 | +0.00% | 5.3266 |
| crypto | 1.1651 | 1.1469 | -1.56% | 1.1630 |
| deltablue | 1.4804 | 1.4763 | -0.28% | 1.4799 |
| earley-boyer | 1.1609 | 1.1500 | -0.94% | 1.1603 |
| gbemu | 9.7901 | 9.6794 | -1.13% | 9.7697 |
| mandreel | 63.3703 | 61.4328 | -3.06% | 62.9994 |
| navier-stokes | 2.1538 | 2.1367 | -0.79% | 2.1536 |
| pdfjs | 3.7982 | 3.7584 | -1.05% | 3.7883 |
| raytrace | 1.5352 | 1.5277 | -0.48% | 1.5349 |
| regexp | 4.4545 | 4.4456 | -0.20% | 4.4522 |
| richards | 1.2211 | 1.2165 | -0.38% | 1.2198 |
| splay | 4.3859 | 4.3793 | -0.15% | 4.0223 |
| typescript | 17.6761 | 17.6155 | -0.34% | 17.6653 |
| zlib | 158.6806 | 156.6834 | -1.26% | 150.0109 |
| plb-binarytrees | 0.2273 | 0.2256 | -0.73% | 0.1745 |
| plb-nbody | 0.4514 | 0.4450 | -1.42% | 0.4255 |
| plb-spectral-norm | 0.3900 | 0.3851 | -1.24% | 0.3898 |
| page | 0.3395 | 0.3391 | -0.14% | 0.3437 |
| startup | 0.0263 | 0.0263 | -0.03% | 0.0261 |

## Zoo scores (three-run medians; higher is better)

Original harness, warm units, exact QuickJS-NG; CPU 15 under both locks on the shared host.
Current head-to-head scores, not isolated speedups.

| Score | Ferroscript | QuickJS-NG | F/Q |
| --- | ---: | ---: | ---: |
| Richards | 2,051 | 1,206 | 1.70 |
| DeltaBlue | 2,036 | 1,175 | 1.73 |
| Crypto | 2,565 | 1,184 | 2.17 |
| RayTrace | 2,735 | 1,471 | 1.86 |
| EarleyBoyer | 6,285 | 2,483 | 2.53 |
| RegExp | 874 | 409 | 2.14 |
| Splay | 4,921 | 2,966 | 1.66 |
| SplayLatency | 3,744 | 9,959 | 0.38 |
| NavierStokes | 5,378 | 1,785 | 3.01 |
| PdfJS | 6,437 | 5,215 | 1.23 |
| Mandreel | 1,089 | 999 | 1.09 |
| MandreelLatency | 8,435 | 6,147 | 1.37 |
| Gameboy | 8,453 | 8,319 | 1.02 |
| CodeLoad | 393 | 23,090 | 0.02 |
| Box2D | 6,014 | 5,374 | 1.12 |
| zlib | 2,001 | 2,279 | 0.88 |
| Typescript | 27,474 | 15,472 | 1.78 |

## Numbers-lane validation after integration

All 14 default/unoptimized JS cases and both 14-case encode-checked corpora pass.
Threshold-2: 134 entries, 34 compilations; independent threshold-inf: zero regressions. agents.py check passes.
An initial misplaced filter selected ignored probes (9 missing-input failures); focused reruns pass. No Test262 runner was invoked.
Cold page: 1.155004 -> 1.154557G instructions (-0.039%); final 165 ms median on locked CPU 14.
Page faults 11,307 -> 11,284; sampled private peaks 66.2 -> 66.3 MiB (2ms). No memory win.
Default CLI vs QJS: 65.0/35.0 MiB, 11,377/8,678 faults, 171/192 ms (shared host).
Bowser preparation vs main probe 8b7618cf: base 0.8620 -> 0.8649G, TS 1.2718 -> 1.2765G
(+0.33%/+0.37%; includes other source changes). Warm startup instructions stay within 0.06%.
No new allocations/copies/caches/roots, ABI or retained capacity. Immutable boxes, signed
zero, coercion order, getters, BigInts and general fallbacks are covered.
Operand reuse needs hints-v2’s numeric return-contract work; its prototype was discarded.
Typed-array/direct-call and hinted-read hotspots stay with their owners; CodeLoad stays with zoo-perf.
Next: call-count instrumentation, Number reuse with a proved return contract, and Splay GC/latency.
The fixed-memory gap remains; reducing 49 KiB of code did not measurably change RSS.

The pool uses signed saturation and an unsigned index <256 check. Negative indices,
fractions, non-finite values and negative zero keep the existing fallback. Number
fields are immutable. No new allocations, copies, tables, retained roots or cache
entries are added; allocation traffic and pool size are unchanged. Signed conversion
removes the x86 unsigned 2^31 conversion path; the unchanged raw Wasm size is 1,574,774.

Four focused default/unoptimized whole-module regressions pass. The encode-checked
threshold-2 CLI fixture and independently linked threshold-inf corpus pass. An initial
libtest filter placed before `--` accidentally selected all ignored Rust probes: nine
failed for missing external inputs; the intended threshold-2 corpus passed 4 cases.
Corrected encode-checked threshold-2 Rust corpus: 4 cases, zero failures. No Test262 runner
was invoked. Raw logs and before/after disassembly are under target/runtime-loop-work/.

Scope identity proves the non-null global scope exists, so get_variable skips two
null guards and a narrowing cast before local fallback. Six global/cache/closure
regressions and its 6-case encode-checked threshold-2 selection pass. No state or
allocation was added. OR-zero passes 4 whole-module cases across both variants.
Number operand reuse needs numeric-locals return-contract work owned by hints-v2;
that prototype was discarded. OR-zero only skips a pure RHS conversion. IEEE
comparison orders infinities directly; two Number loads plus NaN checks retain the
internal unordered -1 result. Its 81-pair regression passes both compiler variants;
the combined OR/comparison encode-checked corpus passes 6 cases (zero failures).

Typed-array/direct calls, hinted property reads, compile/eval and native TypeScript
remain with their owning lanes. Boxing, variable lookup and generic bitwise operations
remain sizeable costs. Peak RSS/private-memory improvement is not yet established.

## Allocation batch: latest measurements

See [runtime-alloc.md](runtime-alloc.md) for allocation/layout evidence and limits.
Iteration and release again emit byte-identical runtime Wasm and native text.
Below are exact process instructions; helper values above are sampled estimates.
All workloads have a ready runtime and primed units. The source-cold release page
is measured separately. Baseline is this lane's pre-change binary, not main.

| Workload | Before G | Final G | Change | Main 9ac G | Dynamic allocations before / final |
| --- | ---: | ---: | ---: | ---: | ---: |
| box2d | 1.950202 | 1.950139 | -0.00% | 2.038155 | 1,784,792 / 1,783,917 |
| code-load | 5.648181 | 5.656624 | +0.15% | 5.470322 | N/A |
| crypto | 1.149958 | 1.149706 | -0.02% | 1.242459 | 379,787 / 379,856 |
| deltablue | 1.478470 | 1.477513 | -0.06% | 1.490809 | 215,781 / 213,765 |
| earley-boyer | 1.158297 | 1.156697 | -0.14% | 1.171061 | N/A |
| gbemu | 9.707206 | 9.707409 | +0.00% | 10.114025 | N/A |
| mandreel | 61.618789 | 61.618659 | -0.00% | 66.987481 | N/A |
| navier-stokes | 2.138642 | 2.138566 | -0.00% | 2.244990 | 2,640,529 / 2,640,513 |
| pdfjs | 3.955474 | 3.950201 | -0.13% | 3.893561 | N/A |
| raytrace | 1.530124 | 1.524418 | -0.37% | 1.576246 | 1,661,223 / 1,661,203 |
| regexp | 4.451524 | 4.425991 | -0.57% | 4.444395 | 1,480,966 / 1,480,950 |
| richards | 1.218349 | 1.218282 | -0.01% | 1.290280 | 147,908 / 147,892 |
| splay | 4.381067 | 4.365168 | -0.36% | 4.292880 | 5,182,513 / 5,129,719 |
| typescript | 17.703285 | 17.691509 | -0.07% | 17.690790 | N/A |
| zlib | 157.451425 | 157.440676 | -0.01% | 195.460065 | N/A |
| plb-binarytrees | 0.226466 | 0.207860 | -8.22% | 0.248544 | 347,213 / 347,201 |
| plb-nbody | 0.445838 | 0.445740 | -0.02% | 0.507106 | 736,757 / 736,745 |
| plb-spectral-norm | 0.386264 | 0.386201 | -0.02% | 0.760023 | 10,866 / 10,854 |
| page | 0.443504 | 0.443817 | +0.07% | 0.270256 | 112,969 / 112,690 |
| startup | 0.026938 | 0.026867 | -0.26% | 0.037158 | 6,811 / 6,799 |

Allocation counters normalize a separately instrumented whole module; globals'
constant initializers are excluded, startup functions included. The zero-copy
guard changes no allocations, so the counted capacity policy matches final.
Seven N/A cases have an existing whole-module diagnostic limitation: eval
lowering, dynamic eval, or whole-module Gameboy behavior. Both sides fail alike;
the regular CLI fixed-work execution succeeds for all 20 workloads.

| Optimization | Evidence | Commit |
| --- | --- | --- |
| Reuse a compact shape's matching child | binarytrees instructions -8.21%, Splay -1.09% | 599e1fdb |
| Bulk matching-width copies above four units | 8/16-unit probes -11.5–24.7% | b4af7a75 |
| Count raw helper allocation operators | corrected diagnostic, frozen artifacts supported | c09c0072 |
| Fit four properties in initial storage | 4-field backing allocations 2 -> 1, 88 -> 80 live bytes | 6d776587 |
| Skip zero-length growth copies | 2–8-field construction -0.63–1.30% additional instructions | 1ccdec2e |

Full lib suite: 466 passed, zero failed, 22 ignored; both 8-case filtered tier 0
selections pass (encode-checked threshold 2 and independently linked inf). New
regressions pass default and unoptimized variants. No Test262 was run.

### Release measurements and Zoo scores

Median of three original-suite runs with primed runtime and script units,
alternating frozen main 9ac4339f and the release candidate, CPU 14 under its
measurement lock. Host is shared. Changes include inherited numbers-lane work.

| Zoo score | Main | Candidate | Change |
| --- | ---: | ---: | ---: |
| Richards | 1970 | 2038 | +3.45% |
| DeltaBlue | 1993 | 1900 | -4.67% |
| Crypto | 1363 | 1807 | +32.58% |
| RayTrace | 3583 | 3715 | +3.68% |
| EarleyBoyer | 6439 | 6295 | -2.24% |
| RegExp | 801 | 761 | -4.99% |
| Splay | 4834 | 4990 | +3.23% |
| SplayLatency | 3777 | 3779 | +0.05% |
| NavierStokes | 5290 | 5491 | +3.80% |
| PdfJS | 7377 | 7759 | +5.18% |
| Mandreel | 696 | 1017 | +46.12% |
| MandreelLatency | 5303 | 7693 | +45.07% |
| Gameboy | 6272 | 7212 | +14.99% |
| CodeLoad | 365 | 396 | +8.49% |
| Box2D | 5853 | 6099 | +4.20% |
| zlib | 1553 | 1948 | +25.43% |
| Typescript | 27280 | 27368 | +0.32% |

All 17 scores complete; geometric mean +9.83%; worst change -4.99%.
Scores are secondary wall-time measurements; RegExp and DeltaBlue are close to
the 5% score budget. Fixed-work user instructions remain the primary metric.

Cold tiered page, shared engines/runtime primed, five repetitions under CPU 15's
lock: main 0.203147 s / 1.159920G instructions; release 0.163124 s / 1.151017G.
Correct page output in every run. Separate spawnrss sampling: 65.07 -> 65.16 MiB
peak RSS and 17,213 -> 11,393 faults. These main comparisons include inherited
changes and different host/runtime-loading paths; do not attribute them to allocation
helpers. The isolated iteration-profile before/after comparison is flat: page
RSS 64.92 -> 65.01 MiB, faults 11,580 -> 11,577; sampled private memory
62.50 -> 62.59 MiB. No resident-memory win is established for this batch.
Ordinary release print(0), runtime primed without a distribution directory:
37.306 -> 26.367M instructions; faults 1,211 -> 1,101; least RSS 19.92 -> 17.68
MiB (under the stated 3 MiB noise threshold). No startup regression established.

Large binarytrees(18), 68,332,206 tree objects, two repetitions on CPU 27:
106.3788 -> 97.0720G instructions (-8.75%), about 136 saved per node.

QuickJS head-to-head: seven repetitions on CPU 28, provided harness adapted to
remove wall timing and add perf instructions while the quiet cores were occupied.
Each runtime is primed first; preparation/script units are cold. No wall-time
claim is made from this comparison.

| Workload | Instructions G F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| prepare print(0) | 0.0617 / 0.0020 | 28.0 / 3.5 | 1594 / 260 |
| prepare dom-shim.js | 0.0647 / 0.0046 | 28.5 / 3.5 | 1660 / 294 |
| prepare base.js | 0.9342 / 1.6177 | 57.9 / 35.0 | 9977 / 8631 |
| prepare typescript.js | 1.3520 / 2.2926 | 77.1 / 66.2 | 17185 / 16665 |
| page (prepare + run) | 1.1540 / 1.6591 | 62.5 / 35.1 | 11398 / 8681 |

RSS/fault gaps to QuickJS remain; these helper changes do not achieve the
overnight goal by themselves. See the lane handoff for bounded literal-pooling
and joint small-object-layout follow-ups supported by allocation counts.
