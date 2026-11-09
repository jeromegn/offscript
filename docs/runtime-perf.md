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
