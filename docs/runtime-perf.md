# Numeric runtime performance

Isolated batch: **251.700268 -> 249.072093G instructions (-1.0442%)**.
Release vs supplied main: **265.808368 -> 245.571969G (-7.613%)**; includes the trunk integration and other lanes.
Isolated native runtime text **8,581,120 -> 8,564,736 B (-16 KiB)**; portable runtime Wasm +51 B. No RSS win established.

| Commit | Change | Isolated effect |
| --- | --- | --- |
| b5210120, 414b4052 | resolve requested trunk merge; add fixed-work/regression coverage | source and diagnostics only |
| cfe393f2 | wide ToInt32 significand extraction | matrix -0.0320%; large conversions save 7–8 instructions/iteration; helper 320 -> 224 native B |
| 83baa71b | IEEE magnitude guard in unit-local ToInt32 | matrix -0.8365%; unboxed driver saves ~3 instructions/iteration |
| 681daeb2 | primitive Number bypass in ToNumeric | matrix -0.2042%; mixed drivers save 98–109 instructions/iteration |
| a10a2cc3 | primitive BigInt bypass too | matrix +0.0268% vs Number-only; BigInt driver saves another 254 instructions/iteration |

Mixed Number drivers retain an 82–103 instruction saving vs baseline after the BigInt follow-up; BigInt pairs save 224 vs baseline.
For exponents 63..83, significand shifts replace floating modulo. Positive zero in the cold path preserves ToInt32 semantics and prevents common-path register moves.
Addition cast-guard trial discarded: emitted native code was identical. The first significand form added hot moves and was discarded.

## Method and correctness

20 fixed workloads: 15 Zoo scripts (17 scores), three PLB kernels, page and startup. Ready runtimes and primed units; CPUs 20–29, no timing lock.
Runtime-loop/release runtime Wasm/native text, all 20 unit Wasm files and 36 unit native text sections match byte for byte. Host-profile process counts are never mixed.
472 library tests pass (22 ignored); 16 final whole-module variants pass; encode-checked threshold-2 corpus: 10 variants, 62 entries, 30 compilations.
Threshold-inf corpus: 10 variants, 39,684 interpreter entries, zero compilations, zero failures. No Test262 runner invoked. agents.py check passes.
Signed zero, NaN, exponent boundaries/mixed mantissas, immutable aliases, wrappers, BigInts, prototype hooks, conversion/error order and general fallbacks are covered.
No new allocations, copies, retained roots/capacities, host crossings, cache ABI or unit format. Number and BigInt boxes are reused exactly as the old conversion returned them.
Counter probe is separate; its runtime SHA matches the measured CLI. Diagnostic SharedArrayBuffer support is absent for spectral-norm; normal CLI spectral-norm passes.
An initial misplaced lib filter selected ignored Rust probes; corrected focused runs pass. No Test262 runner was invoked.

## Top 50 helpers, final release

Self instructions are sampling estimates including inlining effects. Entries cover 19/20 workloads and are logical-entry lower bounds.
Dynamic-unit-local helpers are uninstrumented. Zero counts mean unavailable; instructions/entry are upper estimates.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 8.97% | 19,562,010,534 | >=0 | N/A |
| fs_get_numeric_index | 8.16% | 17,788,455,342 | >=114,759,054 | <=155.0 |
| get_variable | 5.49% | 11,963,676,930 | >=144,864,509 | <=82.6 |
| fs_bit_or | 3.46% | 7,540,327,584 | >=75,327,183 | <=100.1 |
| get_property_or_array_value | 3.24% | 7,073,284,622 | >=44,473,729 | <=159.0 |
| fs_read_named_property_at | 2.79% | 6,081,334,094 | >=97,411,820 | <=62.4 |
| fs_box_number | 2.71% | 5,900,816,035 | >=302,621,897 | <=19.5 |
| fs_typedarray_set_f64_fast | 2.61% | 5,690,060,793 | >=80,619,234 | <=70.6 |
| fs_set_numeric_number | 2.33% | 5,071,893,492 | >=71,374,126 | <=71.1 |
| fs_set_numeric_index | 2.32% | 5,068,045,743 | >=53,018,869 | <=95.6 |
| add | 2.08% | 4,542,125,379 | >=65,260,888 | <=69.6 |
| fs_element_split_index | 1.92% | 4,181,385,471 | >=37,331,861 | <=112.0 |
| fs_typedarray_get_f64_fast | 1.71% | 3,719,303,273 | >=45,024,048 | <=82.6 |
| fs_pair_add_rn_split | 1.22% | 2,648,854,287 | >=44,238,883 | <=59.9 |
| set_property_value_at | 1.17% | 2,554,369,593 | >=24,326,110 | <=105.0 |
| cast_ref_to_i32_bool | 1.13% | 2,473,235,646 | >=86,450,109 | <=28.6 |
| fs_lazy_value | 0.80% | 1,737,556,777 | >=18,910,307 | <=91.9 |
| fs_call_scalar1_split | 0.64% | 1,405,380,428 | >=12,727,248 | <=110.4 |
| fs_read_method_at | 0.63% | 1,375,124,403 | >=16,802,261 | <=81.8 |
| set_property_or_array_value | 0.55% | 1,208,781,899 | >=11,528,956 | <=104.8 |
| fs_bit_ushr | 0.55% | 1,190,985,120 | >=13,325,058 | <=89.4 |
| fs_string_write | 0.54% | 1,183,331,839 | >=2,895,472 | <=408.7 |
| fs_property_split_at | 0.52% | 1,134,417,881 | >=18,123,537 | <=62.6 |
| loose_equal | 0.48% | 1,047,105,572 | >=16,154,312 | <=64.8 |
| fs_bit_shl | 0.47% | 1,015,631,937 | >=14,426,851 | <=70.4 |
| set_property_value_miss | 0.39% | 849,049,394 | >=6,755,034 | <=125.7 |
| fs_is_uint8array | 0.39% | 845,322,977 | >=51,112,863 | <=16.5 |
| fs_call_scalar0 | 0.34% | 751,575,828 | >=7,128,444 | <=105.4 |
| fs_lazy_box | 0.33% | 717,256,551 | >=17,760,144 | <=40.4 |
| fs_pair_local_box | 0.33% | 710,408,045 | >=12,513,483 | <=56.8 |
| fs_pair_add_ns_split | 0.32% | 704,873,614 | >=13,779,647 | <=51.2 |
| fs_call_scalar1 | 0.32% | 697,326,006 | >=5,950,602 | <=117.2 |
| fs_pair_add_rr_split | 0.31% | 665,300,337 | >=14,548,790 | <=45.7 |
| fs_bit_and | 0.30% | 657,918,795 | >=8,577,745 | <=76.7 |
| fs_bitwise | 0.27% | 592,954,666 | >=3,786,053 | <=156.6 |
| fs_pair_add_lr_split | 0.27% | 591,246,486 | >=10,044,758 | <=58.9 |
| fs_call_scalar3 | 0.27% | 582,284,507 | >=1,365,859 | <=426.3 |
| fs_pair_add_ln_split | 0.26% | 574,565,173 | >=14,994,211 | <=38.3 |
| is_null_or_undefined | 0.26% | 558,820,773 | >=58,714,990 | <=9.5 |
| ToNumber | 0.25% | 534,120,755 | >=7,725,038 | <=69.1 |
| ToNumeric | 0.23% | 509,349,856 | >=12,209,099 | <=41.7 |
| fs_read_named_property_miss | 0.23% | 506,301,160 | >=7,087,262 | <=71.4 |
| fs_pair_add_nr_split | 0.22% | 488,010,226 | >=12,738,732 | <=38.3 |
| fs_call_scalar | 0.21% | 467,046,126 | >=32,320,896 | <=14.5 |
| fs_get_property_value_walk | 0.20% | 444,304,388 | >=1,167,538 | <=380.5 |
| fs_call_scalar2 | 0.20% | 427,013,083 | >=3,267,792 | <=130.7 |
| ToPrimitive | 0.19% | 408,916,832 | >=7,412,930 | <=55.2 |
| strict_equal | 0.18% | 389,127,929 | >=4,980,556 | <=78.1 |
| fs_new_literal | 0.17% | 380,102,732 | >=970,967 | <=391.5 |
| sub | 0.17% | 361,201,288 | >=5,080,452 | <=71.1 |

## Release fixed-work matrix

| Workload | Main G | Final G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.9402 | 1.8841 | -2.891% |
| code-load | 5.3267 | 5.3195 | -0.135% |
| crypto | 1.1448 | 0.9188 | -19.741% |
| deltablue | 1.4758 | 1.4525 | -1.578% |
| earley-boyer | 1.1494 | 1.1412 | -0.708% |
| gbemu | 9.6591 | 9.0745 | -6.053% |
| mandreel | 61.0618 | 57.3881 | -6.016% |
| navier-stokes | 2.1365 | 1.9800 | -7.325% |
| pdfjs | 3.7484 | 3.5792 | -4.513% |
| raytrace | 1.5275 | 1.4893 | -2.502% |
| regexp | 4.4433 | 4.3923 | -1.147% |
| richards | 1.2152 | 1.1981 | -1.402% |
| splay | 4.0157 | 3.9462 | -1.729% |
| typescript | 17.6046 | 17.4197 | -1.050% |
| zlib | 148.0178 | 133.0778 | -10.093% |
| plb-binarytrees | 0.1728 | 0.1567 | -9.321% |
| plb-nbody | 0.4191 | 0.4126 | -1.547% |
| plb-spectral-norm | 0.3849 | 0.3729 | -3.120% |
| page | 0.3386 | 0.3421 | +1.032% |
| startup | 0.0261 | 0.0261 | +0.256% |

## Page, preparation and remaining memory costs

Cold page, ready runtime/engines, seven runs: 1.152454 -> 1.153826G instructions; faults 11,396 -> 11,157.
Least page RSS 63.59 -> 66.65 MiB; sampled private peaks (2ms) 38.77 -> 40.04 MiB.
Warm startup, nine direct-RSS runs: supplied main/final 15.50/23.14 MiB, faults 1,200/1,137. Isolated runtime-loop RSS 15.42 -> 15.18 MiB.
The release startup RSS increase vs supplied main remains unattributed; it is absent in the isolated host profile. Attribute fixed host/image residency with smaps and fault call paths before claiming a memory improvement.
Warm startup process instructions: 26.360/26.397M main/final (+0.141%; includes integration). Isolated matrix startup stays within 0.04%.
Bowser base preparation, ready runtime: 0.933239 -> 0.933227G; least RSS 57.5/60.6 MiB. Three runs.
Bowser typescript preparation, ready runtime: 1.351239 -> 1.350957G; least RSS 79.4/81.4 MiB. Three runs.
QuickJS head-to-head, seven runs on locked CPU 15: page F/Q 178/194 ms, RSS 67.6/35.0 MiB, faults 11,188/8,679. Shared-host timings describe this run only.
Six setup-subtracted Zoo instruction kernels improve 1.16%–19.78% vs supplied main. RSS/fault gaps to QuickJS remain.
CLI SHAs main/final: 7093ff1356d68339/24aca5dbcc21f024. Raw receipts/profiles/proofs: target/runtime-loop-work/numbers5-* and micro-{int32-sunk,inline,tonumeric,bigint}.

## Zoo scores

Three-run medians, original harness, locked CPU 14 on the shared host. Dispersion prevents claims of isolated wall-score wins.

| Score | Ferroscript | QuickJS-NG | F/Q |
| --- | ---: | ---: | ---: |
| Richards | 2,023 | 1,168 | 1.73 |
| DeltaBlue | 1,964 | 1,136 | 1.73 |
| Crypto | 3,112 | 1,167 | 2.67 |
| RayTrace | 3,996 | 2,422 | 1.65 |
| EarleyBoyer | 6,361 | 2,336 | 2.72 |
| RegExp | 821 | 391 | 2.10 |
| Splay | 5,346 | 2,594 | 2.06 |
| SplayLatency | 4,360 | 5,549 | 0.79 |
| NavierStokes | 5,243 | 1,798 | 2.92 |
| PdfJS | 7,052 | 4,953 | 1.42 |
| Mandreel | 1,067 | 937 | 1.14 |
| MandreelLatency | 7,863 | 5,633 | 1.40 |
| Gameboy | 8,200 | 8,022 | 1.02 |
| CodeLoad | 381 | 20,390 | 0.02 |
| Box2D | 6,121 | 5,300 | 1.15 |
| zlib | 2,176 | 2,227 | 0.98 |
| Typescript | 26,432 | 14,407 | 1.83 |

## Earlier function-call lane measurements

| Score | Ferroscript | QuickJS-NG | F/Q |
| --- | ---: | ---: | ---: |
| Richards | 1,166 | 904 | 1.29 |
| DeltaBlue | 1,380 | 975 | 1.42 |
| Crypto | 2,307 | 947 | 2.44 |
| RayTrace | 2,340 | 1,675 | 1.40 |
| EarleyBoyer | 6,459 | 2,550 | 2.53 |
| RegExp | 741 | 377 | 1.97 |
| Splay | 4,776 | 2,616 | 1.83 |
| SplayLatency | 4,202 | 7,211 | 0.58 |
| NavierStokes | 5,168 | 1,785 | 2.90 |
| PdfJS | 7,219 | 5,157 | 1.40 |
| Mandreel | 1,103 | 966 | 1.14 |
| MandreelLatency | 8,226 | 5,865 | 1.40 |
| Gameboy | 8,190 | 8,222 | 1.00 |
| CodeLoad | 344 | 18,759 | 0.02 |
| Box2D | 5,300 | 4,798 | 1.10 |
| zlib | 1,476 | 2,238 | 0.66 |
| Typescript | 24,305 | 8,975 | 2.71 |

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
Direct truthiness-cast trial: helper 688 -> 624 native B and full native text -8 KiB, but fixed-driver instructions flat; discarded before the full matrix.
Splay still spends ~1.7G sampled instructions in two mark-compact routines. Property/call and indexed/typed-array hotspots remain with their owners.
Next: add/pair arithmetic, generated-helper counts across dynamic units and diagnostic shared-memory services; fixed-memory/GC work remains with its owners.
Integration: merged test262/trunk for the current numbers session; retained this lane report.

## Call lane: cached constructor eligibility

20-workload matrix after cd6234cc: 252.135309 -> 252.238200G (+0.0408%, flat).
200k-construction medians save 10.84/15.85/45.85 instructions per ordinary/class/bound construction; derived/proxy misses add 17.14/13.13. Native text +16 KiB.
Ready runtimes and warm units; same runtime-loop host profile. Self instructions below are sampled estimates; entry counts were not collected this session.
Semantics, validation and memory limitations: [runtime-calls.md](runtime-calls.md).

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 8.84% | 19,524,324,100 | N/A | N/A |
| fs_get_numeric_index | 8.01% | 17,682,564,991 | N/A | N/A |
| get_variable | 4.91% | 10,841,328,433 | N/A | N/A |
| fs_bit_or | 3.59% | 7,931,082,098 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.12% | 6,890,359,438 | N/A | N/A |
| fs_read_named_property_at | 3.11% | 6,871,577,903 | N/A | N/A |
| fs_box_number | 2.92% | 6,440,330,409 | N/A | N/A |
| get_property_or_array_value | 2.81% | 6,203,600,244 | N/A | N/A |
| fs_set_numeric_number | 2.47% | 5,462,153,255 | N/A | N/A |
| fs_set_numeric_index | 2.30% | 5,079,551,165 | N/A | N/A |
| add | 1.95% | 4,299,622,333 | N/A | N/A |
| fs_element_split_index | 1.73% | 3,824,793,808 | N/A | N/A |
| fs_typedarray_get_f64_fast | 1.59% | 3,513,737,630 | N/A | N/A |
| cast_ref_to_i32_bool | 1.20% | 2,657,686,397 | N/A | N/A |
| set_property_value_at | 1.06% | 2,351,988,662 | N/A | N/A |
| fs_pair_add_rn_split | 1.04% | 2,286,220,709 | N/A | N/A |
| fs_lazy_value | 0.81% | 1,797,245,628 | N/A | N/A |
| fs_read_method_at | 0.69% | 1,526,048,430 | N/A | N/A |
| fs_call_scalar1_split | 0.65% | 1,434,727,795 | N/A | N/A |
| fs_property_split_at | 0.61% | 1,338,441,303 | N/A | N/A |
| fs_pair_add_ln_split | 0.60% | 1,322,721,764 | N/A | N/A |
| fs_bit_shl | 0.59% | 1,298,784,506 | N/A | N/A |
| set_property_or_array_value | 0.52% | 1,151,102,964 | N/A | N/A |
| loose_equal | 0.50% | 1,107,284,284 | N/A | N/A |
| fs_bit_ushr | 0.49% | 1,073,502,937 | N/A | N/A |
| fs_pair_add_ns_split | 0.45% | 984,787,294 | N/A | N/A |
| fs_string_write | 0.43% | 953,834,162 | N/A | N/A |
| fs_is_uint8array | 0.41% | 904,826,554 | N/A | N/A |
| fs_call_scalar0 | 0.36% | 795,957,513 | N/A | N/A |
| fs_call_scalar1 | 0.35% | 764,231,348 | N/A | N/A |
| fs_pair_local_box | 0.34% | 741,456,634 | N/A | N/A |
| fs_read_named_property_miss | 0.33% | 720,564,648 | N/A | N/A |
| fs_pair_add_rr_split | 0.32% | 713,653,281 | N/A | N/A |
| set_property_value_miss | 0.32% | 698,637,547 | N/A | N/A |
| fs_pair_add_nr_split | 0.29% | 650,677,598 | N/A | N/A |
| ToNumber | 0.28% | 616,765,193 | N/A | N/A |
| ToPrimitive | 0.27% | 599,273,312 | N/A | N/A |
| fs_bitwise | 0.27% | 590,580,748 | N/A | N/A |
| fs_lazy_box | 0.25% | 560,732,419 | N/A | N/A |
| fs_pair_mul_rr_split | 0.24% | 532,255,211 | N/A | N/A |
| fs_bit_and | 0.22% | 491,595,286 | N/A | N/A |
| less_than | 0.22% | 480,404,762 | N/A | N/A |
| is_null_or_undefined | 0.21% | 470,353,392 | N/A | N/A |
| sub | 0.20% | 452,759,580 | N/A | N/A |
| strict_equal | 0.20% | 451,055,801 | N/A | N/A |
| fs_call_scalar3 | 0.20% | 433,131,004 | N/A | N/A |
| ToNumeric | 0.18% | 408,245,629 | N/A | N/A |
| fs_compact_append | 0.18% | 405,575,611 | N/A | N/A |
| fs_call_scalar2 | 0.18% | 404,447,921 | N/A | N/A |
| fs_call_scalar | 0.16% | 361,009,384 | N/A | N/A |


## Call lane: scalar bound construction

Isolated 100k-construction medians save 159–470 instructions per eligible construction (6.4–16.7%). Ordinary zero/one-prefix calls stay flat (-0.084%/+0.002%). Constructor misses add 91–96 instructions (up to 3.25%); generic-entry controls stay flat.
Native text +8 KiB; portable Wasm +664 B. Immutable private-reference dispatch keeps metadata allocation out of the ordinary entry. Incoming and prefix-copy vectors disappear for plain scalar targets; metadata allocation and genuine argument snapshots remain.
Validation and measurements: [runtime-calls.md](runtime-calls.md). Full release matrix follows.

## Call lane: final release validation

Isolated loop: 252.135309 -> 252.240283G (+0.0416%, flat); release/frozen main: 265.810771 -> 248.731533G (-6.43%, includes inherited work).
Runtime and all 19 matching unit native/Wasm pairs agree across host profiles. Code +24 KiB, portable Wasm +2,052 B. Cold page -0.40% instructions, peak RSS unchanged at 65.19 MiB, faults 11,330/11,329. No memory win.
Splay +7.61% vs frozen main is inherited: own session-start/final release 2.001762156/2.001623607G (-0.0069%, seven samples). Timed Crypto fluctuated -38.7% to +5.94%; instructions are primary.
474 lib tests, 14 JS variants, both 14-case corpora and 14 production CLI cases pass. No Test262. Full numbers, fixed costs, constructor miss costs and remaining work: [runtime-calls.md](runtime-calls.md).

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_get_numeric_index | 8.86% | 19,563,955,746 | N/A | N/A |
| fs_element_int32_index | 8.49% | 18,744,434,613 | N/A | N/A |
| get_variable | 5.75% | 12,693,360,242 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.31% | 7,297,238,423 | N/A | N/A |
| fs_read_named_property_at | 3.13% | 6,907,348,047 | N/A | N/A |
| fs_bit_or | 2.95% | 6,520,063,183 | N/A | N/A |
| get_property_or_array_value | 2.86% | 6,317,268,133 | N/A | N/A |
| fs_set_numeric_number | 2.83% | 6,238,675,884 | N/A | N/A |
| fs_box_number | 2.79% | 6,165,975,618 | N/A | N/A |
| fs_element_split_index | 2.14% | 4,733,195,131 | N/A | N/A |
| fs_typedarray_get_f64_fast | 1.91% | 4,221,823,499 | N/A | N/A |
| fs_set_numeric_index | 1.87% | 4,127,888,370 | N/A | N/A |
| cast_ref_to_i32_bool | 1.36% | 3,005,169,071 | N/A | N/A |
| fs_pair_add_ns_split | 1.08% | 2,386,828,313 | N/A | N/A |
| fs_pair_add_rn_split | 1.06% | 2,330,100,905 | N/A | N/A |
| add | 1.04% | 2,306,139,030 | N/A | N/A |
| set_property_value_at | 0.93% | 2,060,904,048 | N/A | N/A |
| fs_lazy_value | 0.79% | 1,743,305,190 | N/A | N/A |
| fs_read_method_at | 0.66% | 1,462,094,770 | N/A | N/A |
| fs_call_scalar1_split | 0.63% | 1,392,737,209 | N/A | N/A |
| fs_is_uint8array | 0.51% | 1,118,477,369 | N/A | N/A |
| fs_string_write | 0.50% | 1,107,816,607 | N/A | N/A |
| fs_property_split_at | 0.46% | 1,025,377,987 | N/A | N/A |
| fs_pair_add_ln_split | 0.45% | 997,808,824 | N/A | N/A |
| fs_bit_shl | 0.43% | 948,791,750 | N/A | N/A |
| set_property_value_miss | 0.43% | 945,713,352 | N/A | N/A |
| loose_equal | 0.41% | 906,575,781 | N/A | N/A |
| fs_call_scalar0 | 0.40% | 892,795,841 | N/A | N/A |
| fs_pair_add_rr_split | 0.40% | 890,563,455 | N/A | N/A |
| ToNumber | 0.40% | 876,756,420 | N/A | N/A |
| fs_lazy_box | 0.38% | 847,216,011 | N/A | N/A |
| set_property_or_array_value | 0.37% | 820,324,212 | N/A | N/A |
| fs_read_named_property_miss | 0.34% | 743,780,932 | N/A | N/A |
| fs_pair_local_box | 0.33% | 725,340,395 | N/A | N/A |
| is_null_or_undefined | 0.32% | 717,364,714 | N/A | N/A |
| fs_bitwise | 0.30% | 667,429,124 | N/A | N/A |
| fs_bit_and | 0.29% | 648,595,901 | N/A | N/A |
| fs_call_scalar | 0.28% | 618,975,687 | N/A | N/A |
| fs_call_scalar1 | 0.26% | 564,357,320 | N/A | N/A |
| fs_call_scalar3 | 0.25% | 552,417,089 | N/A | N/A |
| ToNumeric | 0.25% | 543,139,856 | N/A | N/A |
| strict_equal | 0.23% | 517,140,046 | N/A | N/A |
| ToPrimitive | 0.22% | 488,265,147 | N/A | N/A |
| fs_pair_less_than_ee_value | 0.20% | 443,735,765 | N/A | N/A |
| fs_bit_ushr | 0.20% | 436,171,710 | N/A | N/A |
| fs_pair_add_lr_split | 0.18% | 392,595,482 | N/A | N/A |
| fs_compact_append | 0.18% | 390,821,276 | N/A | N/A |
| fs_pair_mul_rr_split | 0.18% | 386,350,355 | N/A | N/A |
| fs_scalar_fallback | 0.17% | 366,672,433 | N/A | N/A |
| is_false | 0.17% | 364,800,198 | N/A | N/A |

## Call lane: avoid a duplicate bound constructor lookup

Move the constructor handoff before reading the bound record in the ordinary
scalar entry. Sixteen fixed drivers (100,000 calls; instructions:u medians of
three, ready runtime, CPUs 20–29) save 33.9–34.1 instructions per construction.
Four unchanged-entry controls move by <=0.07 instructions/call. Four bound-call
and construction JS variants pass. No allocation, retained root or layout change.
See docs/runtime-calls.md for receipts and the baseline identity correction.

## Call lane: skip selected bound wrappers' context setup

Selected small-prefix wrappers now take their own call-depth level and forward
through each target's frontend. The wrapper observes no execution context;
ordinary, generic and constructor entries retain one budget level per wrapper.
Three-sample fixed drivers save 61–68 instructions/call, 124 through two bind
layers, and another 59 per construction. Method and wide-prefix controls are
flat. Twelve default/unoptimized regression variants pass, including repeated
stack overflows and recovery. No extra JS object field, allocation or root.

The marker is activated only while installing the counted scalar/generic
entries; configurations without scalar lowering keep the original protocol.
A relative recursion-capacity regression checks two levels per bound iteration
in default and unoptimized whole modules; both pass.

## Call lane: session 7 final matrix and release

Merged start 3f4ba738; commits 06f63b79, ff16ebbc and ed55f211. Small bound
constructions save 33.9–34.1 instructions from deduplicated lookup and another
~59 from context setup. Ordinary bound calls save 61–68 in sloppy callers;
the strictness matrix spans 2–122. Two bind layers save 124. Bind creation adds
4.05 instructions (+0.060%); bind-and-call-once still saves 57.98 (-0.80%).

Ready runtime, fixed-work, instructions:u on CPUs 20–29: isolated full matrix
249.621037 -> 249.627459G (+0.0026%, flat). Release/frozen-main matrix
246.032092 -> 246.107799G (+0.0308%, includes inherited work). Runtime Wasm
and native text and 19 matching unit Wasm/native pairs match across profiles.
Native text stays 8,605,696 B; portable Wasm +199 B; serialized image +456 B.
No new JS object field, allocation, buffer, copy or growing cache is introduced.

Self instructions below are sampling estimates. Separate entry counts cover
19/20 workloads: the diagnostic host rejects SharedArrayBuffer for spectral-norm,
confirmed by a tiny diagnostic, while the normal CLI passes it. Every count is
a lower bound; dynamic-unit-local generated helpers may also be uninstrumented.
Instructions/entry are upper-bound estimates affected by inlining. Zero counted
entries do not mean a helper was unused. Raw receipts: calls7-final-loop.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_get_numeric_index | 8.18% | 17,844,301,268 | >=114,759,051 | <=155.5 |
| fs_element_int32_index | 8.12% | 17,711,692,438 | >=0 | N/A |
| get_variable | 5.32% | 11,595,438,960 | >=144,864,509 | <=80.0 |
| fs_bit_or | 3.26% | 7,102,964,333 | >=75,327,183 | <=94.3 |
| fs_read_named_property_at | 3.23% | 7,036,831,447 | >=97,411,809 | <=72.2 |
| get_property_or_array_value | 3.06% | 6,664,271,974 | >=44,473,725 | <=149.8 |
| fs_box_number | 2.80% | 6,113,594,319 | >=302,621,591 | <=20.2 |
| fs_typedarray_set_f64_fast | 2.69% | 5,870,038,991 | >=80,619,234 | <=72.8 |
| fs_set_numeric_number | 2.48% | 5,400,149,266 | >=71,374,040 | <=75.7 |
| fs_set_numeric_index | 2.33% | 5,072,801,535 | >=53,018,869 | <=95.7 |
| fs_element_split_index | 1.93% | 4,208,437,297 | >=37,331,858 | <=112.7 |
| add | 1.86% | 4,057,776,913 | >=65,260,888 | <=62.2 |
| fs_typedarray_get_f64_fast | 1.44% | 3,134,251,877 | >=45,024,048 | <=69.6 |
| cast_ref_to_i32_bool | 1.37% | 2,992,367,287 | >=86,450,101 | <=34.6 |
| set_property_value_at | 0.99% | 2,163,495,888 | >=24,326,113 | <=88.9 |
| fs_lazy_value | 0.87% | 1,901,288,438 | >=18,910,301 | <=100.5 |
| fs_pair_add_rn_split | 0.87% | 1,894,634,697 | >=44,238,883 | <=42.8 |
| fs_call_scalar1_split | 0.79% | 1,713,161,067 | >=12,727,248 | <=134.6 |
| fs_read_method_at | 0.76% | 1,664,507,396 | >=16,802,255 | <=99.1 |
| fs_bit_shl | 0.61% | 1,331,736,795 | >=14,426,851 | <=92.3 |
| set_property_or_array_value | 0.56% | 1,220,574,767 | >=11,528,943 | <=105.9 |
| fs_string_write | 0.52% | 1,128,305,253 | >=2,895,474 | <=389.7 |
| fs_property_split_at | 0.51% | 1,121,787,275 | >=18,123,518 | <=61.9 |
| fs_is_uint8array | 0.46% | 997,249,500 | >=51,112,863 | <=19.5 |
| fs_bit_ushr | 0.43% | 943,087,639 | >=13,325,058 | <=70.8 |
| fs_pair_add_ln_split | 0.43% | 940,854,312 | >=14,994,211 | <=62.7 |
| loose_equal | 0.40% | 882,481,612 | >=16,154,312 | <=54.6 |
| fs_call_scalar0 | 0.37% | 811,644,988 | >=7,128,444 | <=113.9 |
| fs_read_named_property_miss | 0.35% | 771,878,491 | >=7,087,260 | <=108.9 |
| fs_call_scalar1 | 0.35% | 753,198,368 | >=5,950,602 | <=126.6 |
| fs_pair_add_nr_split | 0.35% | 752,664,991 | >=12,738,732 | <=59.1 |
| set_property_value_miss | 0.34% | 743,355,340 | >=6,755,024 | <=110.0 |
| fs_bit_and | 0.32% | 692,670,352 | >=8,577,745 | <=80.8 |
| fs_lazy_box | 0.31% | 677,875,798 | >=17,760,138 | <=38.2 |
| fs_pair_local_box | 0.31% | 670,999,809 | >=12,513,473 | <=53.6 |
| fs_bitwise | 0.29% | 638,064,590 | >=3,786,053 | <=168.5 |
| fs_pair_add_rr_split | 0.29% | 629,750,933 | >=14,548,790 | <=43.3 |
| is_null_or_undefined | 0.28% | 620,775,490 | >=58,680,400 | <=10.6 |
| ToNumeric | 0.27% | 587,223,838 | >=12,208,950 | <=48.1 |
| fs_pair_add_ns_split | 0.25% | 546,609,251 | >=13,779,647 | <=39.7 |
| fs_pair_add_lr_split | 0.24% | 517,541,246 | >=10,044,758 | <=51.5 |
| sub | 0.22% | 479,861,557 | >=5,080,452 | <=94.5 |
| fs_call_scalar2 | 0.20% | 443,850,916 | >=3,267,792 | <=135.8 |
| fs_call_scalar3 | 0.20% | 428,478,643 | >=1,365,859 | <=313.7 |
| ToNumber | 0.19% | 422,890,268 | >=7,725,038 | <=54.7 |
| fs_string_concat | 0.18% | 400,260,503 | >=1,612,503 | <=248.2 |
| fs_pair_mul_rr_split | 0.18% | 390,052,616 | >=4,150,911 | <=94.0 |
| less_than | 0.17% | 364,516,097 | >=6,883,679 | <=53.0 |
| fs_pair_less_than_ne_value | 0.15% | 328,312,351 | >=3,797,953 | <=86.4 |
| fs_get_property_value_walk | 0.15% | 317,425,325 | >=1,167,538 | <=271.9 |

Correctness: 474 library tests pass (22 ignored); 12 focused JS variants pass;
relative bound/direct recursion capacity passes with scalar lowering on/off.
Eight encode-checked threshold-2 and eight independent inf cases pass; release
CLI passes 22 encode-checked 2/inf cases. No Test262 runs. See runtime-calls.md
for Zoo, preparation, page, startup and QuickJS measurements and remaining costs.

Cold-page seven-run main/final: 1.146262/1.144858G, 64.74/67.38 MiB,
11,358/11,153 faults. Isolated startup nine-run merged-start/final: +0.014%
instructions, 18.48/17.52 MiB, 1,127/1,106 faults; anonymous memory
3,392/3,396 KiB. Initial startup +8 MiB vs main reverses on repetition; file
residency varies and main maps 4 MiB FilePmdMapped in one captured peak. No RSS
win is claimed. QuickJS RSS/fault and startup gaps remain.

Timed Zoo, CPU 15 lock, shared host: DeltaBlue +2.17%, RayTrace -0.08%,
NavierStokes +4.81%, Splay -1.53%, SplayLatency +4.24% (three pairs).
Richards/Crypto initially -22.7%/-20.4%; five three-build rounds repeat at
+111.38%/-0.19%. Unchanged session-start/final medians are 1,315/1,634 and
2,630/3,088. Absolute scores vary severalfold on unchanged binaries; no wall
win is claimed. Their setup-subtracted instructions remain flat. No source
change was needed after the repeated controls failed to reproduce the drops.
