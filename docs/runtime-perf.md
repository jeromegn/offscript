# Runtime performance lane

Accepted release matrix: **265.808 -> 262.996G instructions (-1.06%)** against frozen main.
Same-profile session baseline: 267.636 -> 264.819G (-1.05%). Native runtime text falls **32 KiB**, 8,605,696 -> 8,572,928.
Runtime Wasm falls 36 bytes. No resident-memory win established.

| Commit | Change | Isolated matrix effect |
| --- | --- | ---: |
| 88579a80 / f507731e | exact median counters; suppress mixed host-profile deltas | smoke checks pass |
| 3352045d | one IEEE exponent guard for ToInt32 | -0.239% |
| 58b701b1 | pool integer-produced boxes before f64 conversion | -0.375% |
| 755d0d45 | reject non-pool IEEE bits before conversion | -0.330% |
| 1039dd43 | cheaper immediate and numeric truthiness | -0.116% |
| 69d6fa57 | smaller saturating conversion; avoid AST self-copies | +0.003%; -16 KiB text |

ea9587ca was reverted by 47d2f9c4: modulo-bound reuse cost zlib **+0.0805%** in alternating five-run medians, despite 4 KiB less native text.

## Method and correctness

`scripts/runtime-loop.sh --label NAME --reps 3`: shared build limits, untimed private runtime/unit cache priming, fixed kernels on CPUs 20–29.
Pass `--release` for release host comparisons. Whole-process medians include host work; sampled guest helper counts exclude it.
Native runtime, all **20 unit Wasm files and 38 unit native text sections match release byte for byte**. Helper rebuilds: 62–90 s; release rebuild: 84 s.
Frozen main CLI SHA-256 `7093ff1356d68339`; accepted CLI `dce640ad328eab1e`; artifacts under `target/runtime-loop-work/`.
Accepted source: **467 library tests**, **22 default/unoptimized runtime JS variants**, and both encode-checked 18-variant corpora pass.
Threshold 2: 116 entries / 62 compilations; independent inf: zero regressions. No Test262. agents.py check passes.
Pool bounds stay 256 computed integers + 256 literal constants. Number wrappers remain independent; signed zero, NaNs, fractions, BigInts and coercion order pass.
Runtime heap paths add no allocations, copies, cache roots or retained capacity. Integer matching compacts the existing instruction Vec; its capacity is retained until module release.

## Top 50 runtime helpers (accepted release)

Share and self instructions are sampling estimates. Calls and instructions/call require entry instrumentation and remain **N/A**.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 8.96% | 21,102,530,431 | N/A | N/A |
| fs_get_numeric_index | 5.38% | 12,677,364,180 | N/A | N/A |
| get_variable | 5.00% | 11,779,832,222 | N/A | N/A |
| fs_typedarray_get_f64_fast | 4.15% | 9,777,716,638 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.34% | 7,868,577,796 | N/A | N/A |
| fs_box_number | 3.15% | 7,412,806,736 | N/A | N/A |
| fs_bit_or | 3.07% | 7,226,631,338 | N/A | N/A |
| fs_read_named_property_at | 2.71% | 6,369,032,539 | N/A | N/A |
| get_property_or_array_value | 2.70% | 6,367,855,211 | N/A | N/A |
| fs_call_scalar_split | 2.21% | 5,198,065,486 | N/A | N/A |
| fs_set_numeric_number | 2.05% | 4,826,773,116 | N/A | N/A |
| fs_set_numeric_index | 1.92% | 4,522,656,014 | N/A | N/A |
| add | 1.63% | 3,836,663,439 | N/A | N/A |
| fs_element_split_index | 1.32% | 3,119,273,966 | N/A | N/A |
| set_property_value_at | 1.07% | 2,513,777,127 | N/A | N/A |
| cast_ref_to_i32_bool | 1.04% | 2,455,416,715 | N/A | N/A |
| fs_pair_add_rn_split | 0.96% | 2,251,310,642 | N/A | N/A |
| fs_lazy_value | 0.96% | 2,249,012,237 | N/A | N/A |
| fs_read_method_at | 0.60% | 1,403,387,850 | N/A | N/A |
| fs_bit_ushr | 0.57% | 1,335,288,103 | N/A | N/A |
| fs_pair_add_ns_split | 0.55% | 1,302,392,486 | N/A | N/A |
| fs_string_write | 0.55% | 1,302,232,000 | N/A | N/A |
| fs_pair_add_ln_split | 0.50% | 1,179,605,348 | N/A | N/A |
| is_null_or_undefined | 0.48% | 1,136,158,183 | N/A | N/A |
| IsLessThan | 0.48% | 1,129,724,768 | N/A | N/A |
| set_property_or_array_value | 0.47% | 1,104,052,213 | N/A | N/A |
| fs_property_split_at | 0.45% | 1,069,797,162 | N/A | N/A |
| set_property_value_miss | 0.45% | 1,064,962,236 | N/A | N/A |
| fs_bitwise | 0.43% | 1,006,886,337 | N/A | N/A |
| fs_pair_add_rr_split | 0.41% | 968,943,143 | N/A | N/A |
| fs_pair_local_box | 0.39% | 929,504,882 | N/A | N/A |
| loose_equal | 0.36% | 844,402,449 | N/A | N/A |
| ToPrimitive | 0.35% | 832,568,010 | N/A | N/A |
| fs_read_named_property_miss | 0.35% | 829,349,096 | N/A | N/A |
| fs_is_uint8array | 0.35% | 822,133,524 | N/A | N/A |
| fs_call_scalar0 | 0.33% | 770,455,484 | N/A | N/A |
| fs_bit_shl | 0.30% | 703,549,076 | N/A | N/A |
| fs_call_scalar1 | 0.26% | 615,431,383 | N/A | N/A |
| ToNumeric | 0.26% | 610,423,374 | N/A | N/A |
| fs_call_scalar3 | 0.24% | 559,141,375 | N/A | N/A |
| is_primitive | 0.21% | 490,381,125 | N/A | N/A |
| sub | 0.19% | 445,289,185 | N/A | N/A |
| fs_get_property_value_walk | 0.19% | 437,830,317 | N/A | N/A |
| propertymap_get | 0.18% | 429,305,182 | N/A | N/A |
| fs_lazy_box | 0.18% | 424,772,952 | N/A | N/A |
| fs_call_scalar | 0.16% | 371,296,838 | N/A | N/A |
| fs_bit_and | 0.16% | 370,492,191 | N/A | N/A |
| fs_call_scalar2 | 0.15% | 360,193,204 | N/A | N/A |
| fs_new_literal | 0.15% | 346,993,766 | N/A | N/A |
| strict_equal | 0.14% | 323,590,111 | N/A | N/A |

## Release fixed-work matrix

| Workload | Frozen main G | Accepted G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.9402 | 1.9235 | -0.86% |
| code-load | 5.3267 | 5.3342 | +0.14% |
| crypto | 1.1448 | 1.1307 | -1.23% |
| deltablue | 1.4758 | 1.4656 | -0.69% |
| earley-boyer | 1.1494 | 1.1463 | -0.26% |
| gbemu | 9.6591 | 9.5904 | -0.71% |
| mandreel | 61.0618 | 60.6865 | -0.61% |
| navier-stokes | 2.1365 | 2.1120 | -1.15% |
| pdfjs | 3.7484 | 3.7181 | -0.81% |
| raytrace | 1.5275 | 1.5181 | -0.62% |
| regexp | 4.4433 | 4.4275 | -0.36% |
| richards | 1.2152 | 1.2013 | -1.14% |
| splay | 4.0157 | 4.0083 | -0.18% |
| typescript | 17.6046 | 17.5060 | -0.56% |
| zlib | 148.0178 | 145.8952 | -1.43% |
| plb-binarytrees | 0.1728 | 0.1721 | -0.40% |
| plb-nbody | 0.4191 | 0.4145 | -1.09% |
| plb-spectral-norm | 0.3849 | 0.3809 | -1.04% |
| page | 0.3386 | 0.3383 | -0.10% |
| startup | 0.0261 | 0.0261 | +0.03% |

All six setup-subtracted gate kernels improve against main: -1.50% to -0.11%; three-run medians, ready runtime and units.
15 Zoo scripts produce 17 score rows including latency. PLB inputs: 10/10000/100. Warm page is bimodal (~338/343M).

## Page, preparation and remaining costs

Cold page: 1.1537 -> 1.1487G; another five-run baseline was 1.1491G (gain range 0.04–0.44%).
Page process faults 11,400 -> 11,384; least RSS 64.02 -> 64.12 MiB.
Sampled private peak 61.86 -> 61.98 MiB; anonymous 31.70 -> 31.81 MiB.
Private sampling is 2ms, seven runs, unique binary inodes to avoid concurrent code sharing changing private-clean attribution. Small RSS changes remain host noise.
Bowser preparation vs main probe: base 0.864814 -> 0.864970G (+0.018%); TS 1.276327 -> 1.276401G (+0.006%). Runtime precompiled untimed.
Warm startup +0.03%; cold-unit startup +0.18%. Source-cold preparation is effectively flat.
Splay samples put 46% in native host code; two mark-compact routines account for 1.71G instructions. Investigate GC in its own lane.
Non-pool Number boxes still allocate 24 bytes. Operand reuse needs hints-v2’s proved return contract; property/call and indexed helpers stay with their owners.

## Zoo scores (three-run medians; higher is better)

Original timed harness on locked CPU 14, shared host; current head-to-head scores, not isolated speedups.

| Score | Ferroscript | QuickJS-NG | F/Q |
| --- | ---: | ---: | ---: |
| Richards | 2,148 | 1,239 | 1.73 |
| DeltaBlue | 2,087 | 1,211 | 1.72 |
| Crypto | 2,682 | 1,255 | 2.14 |
| RayTrace | 4,164 | 2,529 | 1.65 |
| EarleyBoyer | 6,545 | 2,609 | 2.51 |
| RegExp | 744 | 398 | 1.87 |
| Splay | 2,757 | 2,540 | 1.09 |
| SplayLatency | 2,451 | 4,582 | 0.53 |
| NavierStokes | 5,463 | 1,793 | 3.05 |
| PdfJS | 7,479 | 5,390 | 1.39 |
| Mandreel | 987 | 974 | 1.01 |
| MandreelLatency | 7,485 | 5,858 | 1.28 |
| Gameboy | 7,874 | 7,925 | 0.99 |
| CodeLoad | 351 | 18,610 | 0.02 |
| Box2D | 5,358 | 4,903 | 1.09 |
| zlib | 2,146 | 2,290 | 0.94 |
| Typescript | 26,236 | 14,909 | 1.76 |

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

CLI page vs QuickJS-NG: 169/226 ms, 63.8/35.1 MiB, 11,388/8,680 faults (five runs, same quiet-core lock).

## Function-call lane final matrix (1a8e6b62)

Final 20-workload instruction-event matrix, runtime precompiled; sampled self
instructions do not provide call counts. Known-count drivers and full methods
are in [runtime-calls.md](runtime-calls.md). Runtime-loop/release Wasm and native
hashes match; whole-process comparisons require matching host profiles.

Five commits save 38–886 instructions per wide Function.call, 132–240 per small
apply, 32–52 per native argument constructor, 56–60 per small snapshot, and
~52 per mapped-arguments helper call (five in the measured prologue).
Same-profile matrix: 254.075589 -> 254.071820G (-0.0015%, flat). Release vs
frozen 3759cba8: 265.810771 -> 252.257778G (-5.10%), including inherited changes.
Final native text equals merged start; serialized image +256 B, portable Wasm
+428 B. Cold-page instructions/RSS/private memory are flat; no memory win.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 8.38% | 18,810,799,301 | N/A | N/A |
| get_variable | 5.66% | 12,706,238,629 | N/A | N/A |
| fs_get_numeric_index | 5.21% | 11,699,690,009 | N/A | N/A |
| fs_typedarray_get_f64_fast | 3.82% | 8,575,331,530 | N/A | N/A |
| fs_box_number | 3.55% | 7,963,118,755 | N/A | N/A |
| fs_bit_or | 3.50% | 7,845,202,070 | N/A | N/A |
| get_property_or_array_value | 3.08% | 6,909,562,972 | N/A | N/A |
| fs_read_named_property_at | 3.05% | 6,846,296,435 | N/A | N/A |
| fs_typedarray_set_f64_fast | 2.68% | 6,011,557,059 | N/A | N/A |
| fs_set_numeric_number | 2.47% | 5,549,575,618 | N/A | N/A |
| fs_set_numeric_index | 2.14% | 4,808,028,176 | N/A | N/A |
| add | 1.82% | 4,082,055,134 | N/A | N/A |
| fs_element_split_index | 1.82% | 4,076,442,698 | N/A | N/A |
| cast_ref_to_i32_bool | 1.40% | 3,140,414,485 | N/A | N/A |
| set_property_value_at | 1.10% | 2,460,236,346 | N/A | N/A |
| fs_lazy_value | 1.03% | 2,305,245,560 | N/A | N/A |
| fs_call_scalar1_split | 0.68% | 1,519,788,738 | N/A | N/A |
| fs_pair_add_rn_split | 0.67% | 1,500,784,833 | N/A | N/A |
| fs_read_method_at | 0.63% | 1,419,237,186 | N/A | N/A |
| fs_bit_ushr | 0.60% | 1,351,405,653 | N/A | N/A |
| fs_pair_add_ln_split | 0.59% | 1,332,926,155 | N/A | N/A |
| set_property_or_array_value | 0.59% | 1,326,937,869 | N/A | N/A |
| fs_string_write | 0.57% | 1,269,058,882 | N/A | N/A |
| loose_equal | 0.56% | 1,250,030,142 | N/A | N/A |
| fs_bit_shl | 0.55% | 1,243,043,907 | N/A | N/A |
| is_null_or_undefined | 0.48% | 1,080,636,143 | N/A | N/A |
| fs_property_split_at | 0.45% | 1,017,220,949 | N/A | N/A |
| fs_pair_add_ns_split | 0.43% | 972,146,016 | N/A | N/A |
| IsLessThan | 0.41% | 921,289,370 | N/A | N/A |
| fs_pair_local_box | 0.40% | 900,685,510 | N/A | N/A |
| fs_call_scalar0 | 0.37% | 832,767,332 | N/A | N/A |
| fs_pair_add_rr_split | 0.37% | 823,930,058 | N/A | N/A |
| set_property_value_miss | 0.35% | 789,190,031 | N/A | N/A |
| fs_read_named_property_miss | 0.33% | 736,711,236 | N/A | N/A |
| fs_is_uint8array | 0.32% | 728,104,577 | N/A | N/A |
| fs_call_scalar1 | 0.31% | 692,325,284 | N/A | N/A |
| fs_lazy_box | 0.28% | 626,371,581 | N/A | N/A |
| fs_bit_and | 0.25% | 562,479,805 | N/A | N/A |
| fs_bitwise | 0.25% | 553,361,158 | N/A | N/A |
| ToNumber | 0.24% | 546,073,763 | N/A | N/A |
| ToNumeric | 0.23% | 516,332,851 | N/A | N/A |
| ToPrimitive | 0.22% | 498,369,877 | N/A | N/A |
| sub | 0.20% | 450,462,734 | N/A | N/A |
| fs_get_property_value_walk | 0.19% | 433,692,038 | N/A | N/A |
| fs_call_scalar3 | 0.18% | 406,471,358 | N/A | N/A |
| fs_pair_add_lr_split | 0.18% | 405,869,466 | N/A | N/A |
| strict_equal | 0.17% | 386,059,398 | N/A | N/A |
| fs_pair_mul_rr_split | 0.17% | 383,531,858 | N/A | N/A |
| fs_pair_add_nr_split | 0.15% | 334,570,383 | N/A | N/A |
| fs_call_scalar2 | 0.15% | 334,278,108 | N/A | N/A |

Final Zoo instruction gate (three medians, zero-work subtracted): Richards
-1.17%, DeltaBlue -1.54%, Crypto -4.01%, RayTrace -1.91%, NavierStokes -7.26%,
Splay -0.17%. Repeated warm wall scores: Richards +3.25%, Crypto +5.05%,
Splay +2.00%; other scores and the unstable SplayLatency are in the lane doc.
First wall medians varied substantially on repetition; host is shared.

Final release cold page vs main: 1.153694/1.153624G, least RSS 64.45/64.23 MiB,
private peaks 62.36/62.33 MiB. Direct QuickJS page: 163/180 ms, 64.1/35.0 MiB,
11,395/8,680 faults. Memory and startup still trail QuickJS. All 467 library
tests, 14 focused JS variants and both final 20-case tier-0 selections pass.
No Test262 runner was used. No new cache, global root, pool or unit format.

## Function-call lane final release (49c01d6d)

Compiled five-formal calls save 746–874 instructions/invocation (21.31–32.28%).
Shared interpreter handles save another 909–1,011 (9.52–12.11%) versus scope wrappers.
Same-profile matrix is flat (+0.0068%). Release versus frozen main:
265.810771 -> 252.256681G (-5.10%, includes inherited changes).
Native text stays 8,585,216 B; runtime image +96 B; no resident-memory win.
Startup RSS shows +4.37 MiB, predominantly file backed in sampled processes.
Details: [runtime-calls.md](runtime-calls.md). Raw: calls4-shipped.

Self instruction estimates from instruction-period samples; calls and instructions/call are unavailable from sampling (N/A). Whole-process perf stat is exact; its deltas require matching host build profiles.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 8.44% | 18,937,181,950 | N/A | N/A |
| fs_get_numeric_index | 5.39% | 12,094,506,840 | N/A | N/A |
| get_variable | 5.02% | 11,261,131,223 | N/A | N/A |
| fs_typedarray_get_f64_fast | 4.13% | 9,281,574,779 | N/A | N/A |
| get_property_or_array_value | 3.39% | 7,613,014,378 | N/A | N/A |
| fs_box_number | 3.39% | 7,601,802,534 | N/A | N/A |
| fs_bit_or | 3.35% | 7,526,032,562 | N/A | N/A |
| fs_read_named_property_at | 2.89% | 6,491,296,188 | N/A | N/A |
| fs_typedarray_set_f64_fast | 2.51% | 5,630,509,480 | N/A | N/A |
| fs_set_numeric_number | 2.40% | 5,379,536,273 | N/A | N/A |
| fs_set_numeric_index | 2.31% | 5,175,245,598 | N/A | N/A |
| fs_element_split_index | 2.15% | 4,817,118,300 | N/A | N/A |
| add | 1.62% | 3,645,792,451 | N/A | N/A |
| cast_ref_to_i32_bool | 1.18% | 2,641,951,939 | N/A | N/A |
| set_property_value_at | 1.00% | 2,240,996,991 | N/A | N/A |
| fs_lazy_value | 0.76% | 1,708,875,127 | N/A | N/A |
| fs_pair_add_rn_split | 0.73% | 1,634,052,549 | N/A | N/A |
| fs_pair_add_ns_split | 0.68% | 1,533,729,666 | N/A | N/A |
| fs_call_scalar1_split | 0.68% | 1,528,673,423 | N/A | N/A |
| fs_bit_ushr | 0.65% | 1,465,850,361 | N/A | N/A |
| fs_read_method_at | 0.62% | 1,390,997,528 | N/A | N/A |
| fs_pair_add_ln_split | 0.53% | 1,198,094,434 | N/A | N/A |
| fs_property_split_at | 0.53% | 1,195,667,451 | N/A | N/A |
| fs_bit_shl | 0.49% | 1,108,782,626 | N/A | N/A |
| is_null_or_undefined | 0.49% | 1,101,526,320 | N/A | N/A |
| set_property_or_array_value | 0.49% | 1,101,152,858 | N/A | N/A |
| loose_equal | 0.45% | 1,019,550,850 | N/A | N/A |
| fs_string_write | 0.45% | 1,009,291,361 | N/A | N/A |
| fs_pair_local_box | 0.40% | 906,548,136 | N/A | N/A |
| ToNumeric | 0.38% | 845,890,544 | N/A | N/A |
| fs_read_named_property_miss | 0.37% | 828,336,204 | N/A | N/A |
| fs_call_scalar1 | 0.35% | 793,565,025 | N/A | N/A |
| set_property_value_miss | 0.35% | 787,646,953 | N/A | N/A |
| fs_call_scalar0 | 0.35% | 786,539,054 | N/A | N/A |
| fs_lazy_box | 0.32% | 729,442,857 | N/A | N/A |
| ToPrimitive | 0.31% | 685,479,997 | N/A | N/A |
| IsLessThan | 0.30% | 677,674,582 | N/A | N/A |
| fs_is_uint8array | 0.29% | 651,334,661 | N/A | N/A |
| fs_pair_add_rr_split | 0.29% | 641,023,280 | N/A | N/A |
| fs_bitwise | 0.28% | 635,962,564 | N/A | N/A |
| ToNumber | 0.27% | 611,689,096 | N/A | N/A |
| fs_bit_and | 0.23% | 516,169,410 | N/A | N/A |
| sub | 0.21% | 472,478,835 | N/A | N/A |
| fs_call_scalar3 | 0.21% | 466,575,251 | N/A | N/A |
| fs_pair_add_lr_split | 0.20% | 455,816,174 | N/A | N/A |
| strict_equal | 0.19% | 436,621,857 | N/A | N/A |
| is_primitive | 0.18% | 411,030,166 | N/A | N/A |
| fs_compact_append | 0.18% | 406,736,194 | N/A | N/A |
| fs_scalar_function_call | 0.18% | 401,310,725 | N/A | N/A |
| fs_scalar_fallback | 0.17% | 375,869,397 | N/A | N/A |

Final warm timed Zoo scores vs current main (three paired medians, CPU-14 lock,
shared host): Richards +1.20%, DeltaBlue +0.36%, Crypto +3.74%, Raytrace 0%,
Navier-Stokes +3.63%, Splay -0.32%, SplayLatency +2.13%. Page peak RSS repeated
at 64.61/65.04 MiB; no general resident-memory reduction is claimed.
CLI page vs QuickJS-NG: 169/226 ms, 63.8/35.1 MiB, 11,388/8,680 faults (five runs, same quiet-core lock).

## Historical numbers/allocation evidence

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

## Allocation session at 31e3a34e (pre-integration)

Three commits: bc073142 (four-unit width scans), b5b6215f (short string append
padding), 31e3a34e (odd literal backing padding). Exact allocations, layouts,
regressions and limits: [runtime-alloc.md](runtime-alloc.md). Data below excludes
subsequent integration merge e7474d2c; post-merge checks cover the combined tree.
Runtime and all 20 shared unit Wasm/native code artifacts match release byte for
byte. Runtime text/cwasm stay 8,609,792/12,285,816 bytes; raw Wasm grows 200 bytes.
No new runtime cache or retained root. Each runtime is prepared untimed; unit
caches are primed for the fixed-work matrix.

| Workload | Iteration before G | Iteration final G | Isolated change | Release final G | Frozen main G |
| --- | ---: | ---: | ---: | ---: | ---: |
| box2d | 1.949862 | 1.949864 | +0.000% | 1.940186 | 1.940248 |
| code-load | 5.762700 | 5.762445 | -0.004% | 5.317134 | 5.328202 |
| crypto | 1.147786 | 1.147730 | -0.005% | 1.144528 | 1.144660 |
| deltablue | 1.477088 | 1.477152 | +0.004% | 1.474932 | 1.475802 |
| earley-boyer | 1.156146 | 1.156159 | +0.001% | 1.147831 | 1.149370 |
| gbemu | 9.687323 | 9.681089 | -0.064% | 9.652877 | 9.659134 |
| mandreel | 61.247858 | 61.247828 | -0.000% | 61.061813 | 61.061862 |
| navier-stokes | 2.138451 | 2.138439 | -0.001% | 2.136526 | 2.136530 |
| pdfjs | 3.941377 | 3.917794 | -0.598% | 3.720713 | 3.748433 |
| raytrace | 1.524246 | 1.524239 | -0.000% | 1.521839 | 1.527486 |
| regexp | 4.423727 | 4.422319 | -0.032% | 4.416428 | 4.443296 |
| richards | 1.217015 | 1.217009 | -0.000% | 1.215152 | 1.215171 |
| splay | 4.022864 | 3.964304 | -1.456% | 3.961667 | 4.015661 |
| typescript | 17.681912 | 17.679352 | -0.014% | 17.591565 | 17.604661 |
| zlib | 148.774759 | 148.768162 | -0.004% | 148.001884 | 148.022877 |
| plb-binarytrees | 0.173694 | 0.173690 | -0.002% | 0.172837 | 0.172822 |
| plb-nbody | 0.419932 | 0.419937 | +0.001% | 0.419092 | 0.419078 |
| plb-spectral-norm | 0.386037 | 0.386037 | +0.000% | 0.384920 | 0.384924 |
| page | 0.438438 | 0.443417 | +1.136% | 0.343100 | 0.343447 |
| startup | 0.026735 | 0.026719 | -0.062% | 0.026082 | 0.026071 |

Isolated total: 267.597952 -> 267.503687G (-0.0352%, dominated by zlib).
All six Zoo instruction gate cases are flat or improve; Splay improves 1.46%.
At 64 units, string builders use 71/73 allocations (strings on/off) rather than
126/128. A 10,000-builder census falls 1,286,556 -> 736,556 (-42.75%), same live bytes.
Seven-field literals extended by an eighth field retain 120 -> 96 bytes each;
10,000 held objects: 56,344 -> 46,344 dynamic allocations and 240,000 fewer live
bytes. At 200,000 objects: 0.998449 -> 0.860602G instructions, peak RSS
53.2 -> 44.1 MiB, faults 10,509 -> 7,501 (three alternating runs, CPU 29).
Standalone 7/9-field construction costs 0.46%/0.40% more; append cases improve
7.48%/7.19%. No page RSS win established. Tiny width scans cost 0.10–0.15% more.

### Allocation batch top 50 (release)

Self instructions/shares are sampled estimates; calls/instructions per call need
entry instrumentation and remain N/A. Whole-process columns above are exact.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 8.96% | 21,318,457,362 | N/A | N/A |
| fs_get_numeric_index | 5.95% | 14,166,550,937 | N/A | N/A |
| fs_typedarray_get_f64_fast | 4.94% | 11,756,137,309 | N/A | N/A |
| get_variable | 4.78% | 11,366,224,488 | N/A | N/A |
| fs_bit_or | 4.71% | 11,204,343,011 | N/A | N/A |
| fs_typedarray_set_f64_fast | 2.85% | 6,793,442,332 | N/A | N/A |
| get_property_or_array_value | 2.83% | 6,728,735,408 | N/A | N/A |
| fs_box_number | 2.67% | 6,361,689,082 | N/A | N/A |
| fs_read_named_property_at | 2.64% | 6,272,387,069 | N/A | N/A |
| fs_call_scalar_split | 2.21% | 5,256,643,843 | N/A | N/A |
| fs_set_numeric_index | 1.99% | 4,727,296,096 | N/A | N/A |
| fs_set_numeric_number | 1.80% | 4,272,688,439 | N/A | N/A |
| fs_element_split_index | 1.34% | 3,179,296,179 | N/A | N/A |
| add | 1.26% | 3,005,306,897 | N/A | N/A |
| cast_ref_to_i32_bool | 1.13% | 2,695,079,516 | N/A | N/A |
| fs_pair_add_rn_split | 1.07% | 2,550,633,290 | N/A | N/A |
| set_property_value_at | 1.02% | 2,434,379,625 | N/A | N/A |
| fs_lazy_value | 0.72% | 1,708,890,492 | N/A | N/A |
| fs_read_method_at | 0.63% | 1,492,930,591 | N/A | N/A |
| fs_pair_add_ns_split | 0.61% | 1,454,125,758 | N/A | N/A |
| fs_bit_ushr | 0.58% | 1,383,646,749 | N/A | N/A |
| fs_property_split_at | 0.57% | 1,355,584,554 | N/A | N/A |
| fs_pair_add_ln_split | 0.57% | 1,345,558,337 | N/A | N/A |
| is_null_or_undefined | 0.50% | 1,200,190,080 | N/A | N/A |
| fs_bit_shl | 0.50% | 1,184,367,365 | N/A | N/A |
| fs_string_write | 0.41% | 987,352,112 | N/A | N/A |
| loose_equal | 0.41% | 985,814,511 | N/A | N/A |
| fs_call_scalar0 | 0.41% | 983,490,966 | N/A | N/A |
| set_property_or_array_value | 0.38% | 916,107,842 | N/A | N/A |
| fs_pair_add_rr_split | 0.35% | 834,499,808 | N/A | N/A |
| fs_bitwise | 0.34% | 816,407,534 | N/A | N/A |
| IsLessThan | 0.33% | 787,053,796 | N/A | N/A |
| fs_bit_and | 0.33% | 786,445,646 | N/A | N/A |
| fs_is_uint8array | 0.32% | 772,518,185 | N/A | N/A |
| ToNumber | 0.32% | 765,847,021 | N/A | N/A |
| fs_pair_local_box | 0.31% | 732,724,867 | N/A | N/A |
| fs_read_named_property_miss | 0.30% | 716,521,554 | N/A | N/A |
| is_false | 0.30% | 710,081,446 | N/A | N/A |
| fs_call_scalar1 | 0.29% | 695,699,797 | N/A | N/A |
| ToPrimitive | 0.29% | 685,517,856 | N/A | N/A |
| set_property_value_miss | 0.28% | 674,466,406 | N/A | N/A |
| fs_lazy_box | 0.28% | 673,088,692 | N/A | N/A |
| fs_call_scalar3 | 0.21% | 508,490,737 | N/A | N/A |
| ToNumeric | 0.20% | 484,818,465 | N/A | N/A |
| strict_equal | 0.20% | 476,732,088 | N/A | N/A |
| fs_bit_shr | 0.19% | 461,473,343 | N/A | N/A |
| is_primitive | 0.19% | 458,664,092 | N/A | N/A |
| sub | 0.19% | 445,265,838 | N/A | N/A |
| fs_call_scalar | 0.17% | 407,635,895 | N/A | N/A |
| fs_regex_write_units | 0.17% | 405,016,077 | N/A | N/A |

### Allocation batch wall scores and timing limits

Original Zoo suites, both runtimes/units primed, three alternating repetitions
under CPU 14's measurement lock. Host is shared. All 17 scores complete:

| Score | Frozen main | Candidate | Change |
| --- | ---: | ---: | ---: |
| Richards | 1458 | 1176 | -19.34% |
| DeltaBlue | 513 | 542 | +5.65% |
| Crypto | 1837 | 2084 | +13.45% |
| RayTrace | 3806 | 3895 | +2.34% |
| EarleyBoyer | 5434 | 5383 | -0.94% |
| RegExp | 651 | 602 | -7.53% |
| Splay | 3710 | 4726 | +27.39% |
| SplayLatency | 3798 | 4092 | +7.74% |
| NavierStokes | 3499 | 3955 | +13.03% |
| PdfJS | 6426 | 6391 | -0.54% |
| Mandreel | 570 | 552 | -3.16% |
| MandreelLatency | 4011 | 3533 | -11.92% |
| Gameboy | 8241 | 8197 | -0.53% |
| CodeLoad | 352 | 361 | +2.56% |
| Box2D | 2765 | 1950 | -29.48% |
| zlib | 1674 | 1838 | +9.80% |
| Typescript | 19307 | 24131 | +24.99% |

Geometric mean +0.97%. These medians do **not** establish the 5% wall-score gate.

Seven-run repeats under the same owned CPU-14 lease give Richards -55.89%,
RegExp +4.47%, Box2D +36.63%: the latter two reverse their initial losses.
Richards samples span 204–1311 main and 175–1178 candidate, over 6x within
one binary. Richards remains an unresolved wall-time concern despite flat
fixed-work instructions. No performance-budget exception is requested.
The Zoo coordinator alone was paused between cases for sequential repeats;
the current timed child completed normally, and the coordinator resumed after.

Cold tiered e2e, five runs on locked CPU 15, shared runtime/engines primed:
main median 0.200609 s / 1.154200G; candidate 0.220416 s / 1.153740G.
An alternating three-run repeat under the owned CPU-14 lease reverses timing:
main 0.363657 s / 1.154406G, candidate 0.187585 s / 1.153851G. This shared host
cannot establish a stable page wall delta from these runs; instructions stay flat.
Separate cold-page memory: RSS 63.8 -> 63.7 MiB, faults 11,401 -> 11,420,
sampled private 61.79 -> 61.84 MiB. Ordinary cached print(0) instructions and
memory are flat within noise. Bowser source-cold preparation stays within 0.05%
of the supplied main probe. QuickJS comparison remains an instruction win and
an RSS/fault loss: see runtime-alloc.md for values and protocol.

Pre-integration full lib: 469 passed, zero failed, 22 ignored. Post-integration:
18 Rust string tests, 20 whole-module JS variants, and both ten-case tier 0
selections pass. Additional regex/encoding assertions are checked by the CLI
and by the existing JS harness under the shared unit/memory limits. No Test262.
Runtime helpers changed by this lane are retained verbatim after e7474d2c.
Raw data: target/runtime-loop-work/{alloc-literal-uncached,alloc-literal-padding,
alloc-session2-release,literal-padding-memory,session2-zoo-scores,
session2-timing-repeats-core14,session2-page-paired-core14,session2-prepare}.

## Call lane: initialize source closures before allocation

`fs_new_function_at`: 15.0 instructions saved per creation (four 200k-call
drivers, three warm instruction medians, CPUs 20–29). Native helper 415 ->
320 B; frame 80 -> 48 B. No new allocation/layout/cache/root. Same-profile
20-workload matrix 253.806371 -> 253.808644G (+0.00090%, flat). Runtime text
8,597,504 B unchanged; Wasm +23 B. Details and validation: [runtime-calls.md](runtime-calls.md).

Constructor receiver dispatch now skips a duplicated proxy test for ordinary
constructors, preserving bound/proxy traversal. Warm 100k-construction probes:
-4.96 instructions/ordinary new; -13.01/class new. Full matrix -0.0031%;
portable Wasm/native text unchanged. Sixteen focused variants and the new
encode-checked linked case pass. Details: [runtime-calls.md](runtime-calls.md).

Constructor validation now uses a 148-B frameless guard (formerly 3,238 B and
112-B frame), with one shared cold error body and exact protocol-effect edges.
Ordinary/class new save ~12 instructions each. Same-profile matrix -0.0070%;
EarleyBoyer -0.27%, RayTrace -0.21%. Native text +8 KiB (0.095%) from inlining
the shorter guard; one fixed immutable function reference/runtime instance.
Eighteen focused JS variants, both linked encode checks and the protocol-edge
unit test pass. Details: [runtime-calls.md](runtime-calls.md).

Mapped-formal installation verifies the usual local slot/key before general
lookup. Five-formal 200k-call probes save 20/35/50/65 instructions at actual
arities 1/2/3/4, zero-actual control flat. Aliased reads/writes save 65/call.
Native text/serialized image unchanged, portable Wasm +80 B. Fourteen focused
variants and 40-actual encode checks pass. Details: [runtime-calls.md](runtime-calls.md).

## Function-call lane session 5: final release

Runtime precompiled; units warm. CPUs 20–29; two exact process-count samples per
workload. Helper self-instructions are sampled estimates, classified against the
4,186 function names in the runtime Wasm. Calls are unavailable from sampling.
Frozen main probe resolves to 3759cba8; main comparisons include inherited work.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_get_numeric_index | 6.64% | 14,773,215,375 | N/A | N/A |
| get_variable | 5.15% | 11,460,200,143 | N/A | N/A |
| fs_box_number | 3.74% | 8,317,193,245 | N/A | N/A |
| fs_bit_or | 3.14% | 6,998,471,859 | N/A | N/A |
| fs_read_named_property_at | 2.94% | 6,543,565,619 | N/A | N/A |
| get_property_or_array_value | 2.89% | 6,429,699,864 | N/A | N/A |
| fs_typedarray_set_f64_fast | 2.55% | 5,677,129,974 | N/A | N/A |
| fs_set_numeric_number | 2.46% | 5,481,281,867 | N/A | N/A |
| fs_set_numeric_index | 2.08% | 4,636,681,939 | N/A | N/A |
| fs_typedarray_get_f64_fast | 1.95% | 4,330,915,195 | N/A | N/A |
| fs_element_split_index | 1.86% | 4,137,084,875 | N/A | N/A |
| add | 1.85% | 4,111,347,989 | N/A | N/A |
| set_property_value_at | 1.10% | 2,456,011,515 | N/A | N/A |
| cast_ref_to_i32_bool | 1.05% | 2,338,344,871 | N/A | N/A |
| fs_pair_add_rn_split | 1.02% | 2,278,308,191 | N/A | N/A |
| fs_pair_add_ns_split | 0.99% | 2,214,728,187 | N/A | N/A |
| fs_lazy_value | 0.80% | 1,788,628,798 | N/A | N/A |
| fs_read_method_at | 0.80% | 1,783,822,852 | N/A | N/A |
| fs_bit_shl | 0.78% | 1,740,708,283 | N/A | N/A |
| is_null_or_undefined | 0.63% | 1,396,485,075 | N/A | N/A |
| fs_bit_ushr | 0.60% | 1,329,725,859 | N/A | N/A |
| set_property_or_array_value | 0.57% | 1,276,214,686 | N/A | N/A |
| fs_property_split_at | 0.55% | 1,227,111,957 | N/A | N/A |
| fs_call_scalar1_split | 0.53% | 1,183,181,537 | N/A | N/A |
| fs_string_write | 0.51% | 1,136,961,125 | N/A | N/A |
| loose_equal | 0.47% | 1,043,643,508 | N/A | N/A |
| fs_read_named_property_miss | 0.43% | 948,090,206 | N/A | N/A |
| fs_bitwise | 0.39% | 869,722,159 | N/A | N/A |
| set_property_value_miss | 0.37% | 824,578,125 | N/A | N/A |
| fs_pair_add_ln_split | 0.37% | 820,632,456 | N/A | N/A |
| fs_lazy_box | 0.36% | 808,771,722 | N/A | N/A |
| fs_is_uint8array | 0.35% | 768,158,439 | N/A | N/A |
| ToNumber | 0.34% | 750,631,566 | N/A | N/A |
| sub | 0.31% | 682,974,893 | N/A | N/A |
| fs_call_scalar1 | 0.30% | 668,812,599 | N/A | N/A |
| IsLessThan | 0.29% | 651,838,630 | N/A | N/A |
| is_primitive | 0.29% | 636,513,689 | N/A | N/A |
| fs_call_scalar0 | 0.28% | 621,892,290 | N/A | N/A |
| fs_pair_local_box | 0.26% | 577,338,856 | N/A | N/A |
| fs_bit_and | 0.26% | 571,346,907 | N/A | N/A |
| fs_pair_add_rr_split | 0.25% | 552,934,941 | N/A | N/A |
| ToPrimitive | 0.24% | 536,755,233 | N/A | N/A |
| strict_equal | 0.23% | 509,539,149 | N/A | N/A |
| ToNumeric | 0.22% | 500,342,729 | N/A | N/A |
| fs_get_property_value_walk | 0.21% | 460,723,166 | N/A | N/A |
| is_false | 0.20% | 445,642,118 | N/A | N/A |
| fs_pair_less_than_ee_value | 0.16% | 365,545,982 | N/A | N/A |
| fs_call_scalar3 | 0.16% | 360,809,936 | N/A | N/A |
| fs_bit_shr | 0.16% | 360,500,102 | N/A | N/A |
| fs_scalar_fallback | 0.16% | 347,247,440 | N/A | N/A |

Exact process instruction matrix (host release profile on both sides):

| Workload | Main G | Final G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.940244 | 1.909639 | -1.58% |
| code-load | 5.326910 | 5.331437 | +0.08% |
| crypto | 1.144790 | 1.100263 | -3.89% |
| deltablue | 1.475799 | 1.453518 | -1.51% |
| earley-boyer | 1.149368 | 1.118661 | -2.67% |
| gbemu | 9.659057 | 9.431583 | -2.36% |
| mandreel | 61.061854 | 58.027440 | -4.97% |
| navier-stokes | 2.136541 | 1.981723 | -7.25% |
| pdfjs | 3.748432 | 3.649906 | -2.63% |
| raytrace | 1.527487 | 1.481966 | -2.98% |
| regexp | 4.443285 | 4.392236 | -1.15% |
| richards | 1.215172 | 1.200969 | -1.17% |
| splay | 4.015649 | 3.935117 | -2.01% |
| typescript | 17.604606 | 17.533366 | -0.40% |
| zlib | 148.017691 | 136.446284 | -7.82% |
| plb-binarytrees | 0.172818 | 0.170890 | -1.12% |
| plb-nbody | 0.419078 | 0.413173 | -1.41% |
| plb-spectral-norm | 0.384930 | 0.374554 | -2.70% |
| page | 0.340990 | 0.340622 | -0.11% |
| startup | 0.026071 | 0.026215 | +0.55% |

The isolated session matrix is 253.806371 -> 253.781412G (-0.0098%, flat).
Release/main is 265.810771 -> 250.319562G (-5.83%, includes inherited work).
Runtime Wasm/native text and all 19 matching unit Wasm/native pairs are byte-identical
between runtime-loop and release. Four call changes and validation: [runtime-calls.md](runtime-calls.md).

Final validation: 470 library tests pass (22 ignored), 32 focused JS variants,
26-case encode-checked threshold-2 and independent-inf corpora, 8 production
CLI encode checks. No Test262. agents.py check passes.
Warm Zoo scores/main (locked CPU 14, shared host, three paired medians except
five RayTrace pairs): Richards -0.73%, DeltaBlue +2.64%, Crypto -2.04%,
RayTrace -0.80%, NavierStokes +8.60%, Splay +12.96%, SplayLatency +24.70%.
Initial 3-pair RayTrace was -6.36%; repeat included a 1,554 candidate outlier
versus its 3,718 median. Instructions remain primary.
Cold page: 1.153600/1.153251G main/final, 64.92/65.39 MiB peak RSS,
62.82/63.13 MiB private peaks, 11,319/11,321 faults. No resident-memory win.
Locked QuickJS comparison: base prepare 160/179 ms, TS 269/259 ms, page
175/232 ms (F/Q). Fresh F/Q instructions improve 42.3%/41.0%/30.5% for
base/TS/page. Print preparation, peak RSS and faults remain behind QuickJS.
Complete measurements and remaining work: [runtime-calls.md](runtime-calls.md).
