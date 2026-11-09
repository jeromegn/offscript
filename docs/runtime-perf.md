# Runtime tooling performance

Retargeted by the 07:24 integrator note: Uglify first, then Prettier/Terser toward V8 jitless. The numeric batch is committed and measured; no new numeric-family items remain in this lane.

## Baseline and protocol

Own release build, three counted repetitions, CPUs 23–25. Runtime and units primed untimed; setup-subtracted instructions/iteration are primary. All three engines agree on each digest. Wall/cycles below the quiet-core rule are not used for decisions.

| Workload | Ferro G/it | QuickJS-NG G/it | V8 jitless G/it | F/Q | F/V8 |
| --- | ---: | ---: | ---: | ---: | ---: |
| tooling-uglify | 6.698582 | 8.672095 | 3.927317 | 0.772 | 1.706 |
| tooling-prettier | 7.650881 | 7.170798 | 2.997528 | 1.067 | 2.552 |
| tooling-terser | 5.165960 | 5.230443 | 2.351467 | 0.988 | 2.197 |

The retarget note says Uglify is 1.80x QuickJS. Its actual recorded scoreboard is 6.7595G vs 8.6670G (0.780x); this own-build baseline also beats QuickJS. Do not claim this discrepancy as a new optimization. Prettier/Terser remain about 2.55x/2.20x V8 jitless.

## Top 50 helpers, call-family release refresh

Current runtime-calls session 9 profile: 20 fixed workloads, ready runtime and
primed units, own release CLI cd2cf42564730aef. Samples are self-instruction
estimates, affected by inlining. Entry counts come from a separate diagnostic
runtime with identical uninstrumented Wasm; they omit spectral-norm and unit-local
helpers, so all counts are lower bounds and per-entry values are upper estimates.
The diagnostic lacks SharedArrayBuffer for spectral-norm; the normal CLI passes.

Call-family commits 1abcba1b and 14f05272 save 117.96 instructions/opposite-strictness
identity call and 88.95/matching class-method call in fixed-work slope checks.
Isolated matrix: 226.303371 -> 226.311649G (+0.00366%, flat). Release vs supplied
main: 246.039726 -> 223.480020G (-9.17%, includes inherited trunk improvements).
Runtime Wasm/native text are unchanged by this batch. Full receipts and the
memory/score tables are in [runtime-calls.md](runtime-calls.md).
The numeric batch measurements above and matrix below describe the prior session.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 9.66% | 18,687,907,207 | >=0 | N/A |
| fs_get_numeric_index | 4.90% | 9,473,477,340 | >=74,538,965 | <=127.1 |
| fs_bit_or | 3.62% | 7,006,820,058 | >=75,327,181 | <=93.0 |
| fs_typedarray_set_f64_fast | 3.60% | 6,960,249,434 | >=80,619,234 | <=86.3 |
| fs_box_number | 3.15% | 6,102,096,046 | >=302,621,254 | <=20.2 |
| fs_set_numeric_number | 2.95% | 5,702,822,608 | >=71,373,944 | <=79.9 |
| get_property_or_array_value | 2.66% | 5,151,317,627 | >=44,473,718 | <=115.8 |
| fs_typedarray_get_f64_fast | 2.64% | 5,100,891,203 | >=82,296,176 | <=62.0 |
| add | 2.50% | 4,839,744,514 | >=65,260,888 | <=74.2 |
| fs_set_numeric_index | 2.45% | 4,736,198,714 | >=53,018,869 | <=89.3 |
| fs_element_split_index | 2.01% | 3,894,144,362 | >=37,331,845 | <=104.3 |
| cast_ref_to_i32_bool | 1.23% | 2,383,191,850 | >=86,450,069 | <=27.6 |
| fs_pair_add_rn_split | 1.23% | 2,381,807,441 | >=44,238,883 | <=53.8 |
| fs_read_method_at | 0.78% | 1,511,637,586 | >=16,802,245 | <=90.0 |
| fs_bit_shl | 0.70% | 1,352,898,098 | >=14,426,851 | <=93.8 |
| fs_string_write | 0.62% | 1,197,722,729 | >=2,895,473 | <=413.7 |
| fs_set_property_add_at | 0.61% | 1,181,886,521 | >=4,835,114 | <=244.4 |
| fs_call_scalar0 | 0.55% | 1,064,854,113 | >=7,127,590 | <=149.4 |
| fs_bit_ushr | 0.54% | 1,041,495,697 | >=13,325,058 | <=78.2 |
| fs_property_split_at | 0.50% | 971,637,003 | >=14,334,661 | <=67.8 |
| set_property_or_array_value | 0.50% | 969,066,411 | >=11,528,956 | <=84.1 |
| fs_unit_read_at | 0.48% | 935,097,546 | >=51,865,831 | <=18.0 |
| fs_read_named_property_at | 0.47% | 912,752,431 | >=22,788,353 | <=40.1 |
| fs_lazy_box | 0.46% | 887,738,248 | >=17,760,128 | <=50.0 |
| loose_equal | 0.44% | 844,641,569 | >=16,154,312 | <=52.3 |
| fs_pair_add_ln_split | 0.40% | 778,519,994 | >=14,994,211 | <=51.9 |
| fs_pair_local_box | 0.37% | 713,638,310 | >=12,513,487 | <=57.0 |
| fs_pair_add_ns_split | 0.36% | 694,533,618 | >=13,779,647 | <=50.4 |
| fs_read_named_property_miss | 0.36% | 694,285,045 | >=6,627,136 | <=104.8 |
| fs_lazy_value | 0.31% | 602,880,461 | >=18,910,291 | <=31.9 |
| fs_pair_add_lr_split | 0.31% | 599,368,601 | >=10,044,758 | <=59.7 |
| fs_pair_add_nr_split | 0.30% | 577,260,713 | >=12,738,732 | <=45.3 |
| fs_bit_and | 0.29% | 564,580,192 | >=8,577,745 | <=65.8 |
| fs_call_scalar1 | 0.29% | 555,904,259 | >=5,272,540 | <=105.4 |
| fs_pair_add_rr_split | 0.27% | 525,586,118 | >=14,548,790 | <=36.1 |
| ToNumber | 0.26% | 503,636,162 | >=7,725,038 | <=65.2 |
| fs_bitwise | 0.25% | 486,528,482 | >=3,786,053 | <=128.5 |
| sub | 0.25% | 477,189,928 | >=5,080,452 | <=93.9 |
| fs_call_scalar3 | 0.23% | 450,208,831 | >=1,348,535 | <=333.9 |
| ToNumeric | 0.23% | 438,999,417 | >=12,208,718 | <=36.0 |
| fs_get_property_value_walk | 0.22% | 431,105,464 | >=1,167,538 | <=369.2 |
| ToPrimitive | 0.22% | 426,477,725 | >=7,412,930 | <=57.5 |
| fs_read_other_shape_at | 0.21% | 414,091,438 | >=7,453,660 | <=55.6 |
| fs_pair_add_ln_value | 0.20% | 387,956,754 | >=3,389,520 | <=114.5 |
| fs_pair_mul_rr_split | 0.18% | 344,647,278 | >=4,150,911 | <=83.0 |
| greater_than | 0.16% | 311,485,889 | >=2,962,707 | <=105.1 |
| fs_regex_write_units | 0.16% | 306,772,236 | >=210,561 | <=1,456.9 |
| fs_local_string_method_at | 0.16% | 301,089,912 | >=3,844,858 | <=78.3 |
| fs_is_uint8array | 0.15% | 289,210,490 | >=10,892,778 | <=26.6 |
| fs_set_number_key | 0.15% | 288,647,899 | >=4,521,607 | <=63.8 |

## Numeric batch release fixed-work matrix (previous session)
## Profile first

instructions:u profiles at 997 Hz, three fixed iterations, CPUs 20–22. Runtime and full unit primed untimed, private perf maps stay under target/. Profiles include library initialization; Uglify’s dynamic Function initialization still contributes host compiler work. The scoreboard subtracts the zero-iteration setup. Initial concurrent default perf buffers failed; bounded eight-page buffers pass.

| Rank | Uglify | Prettier | Terser |
| --- | --- | --- | --- |
| 1 | fs_instance_of_object (8.07%) | strict_equal (7.09%) | fs_instance_of_object (10.43%) |
| 2 | fs_read_method_at (3.37%) | fs_get_property_value_walk (6.67%) | fs_call_scalar_explicit (5.24%) |
| 3 | cast_ref_to_i32_bool (2.87%) | fs_call_scalar_explicit (3.73%) | get_variable (4.87%) |
| 4 | instance_of (2.81%) | fs_scalar_fallback (3.69%) | fs_scope_read (4.50%) |
| 5 | fs_call_scalar_explicit (2.65%) | get_variable_slow (3.38%) | instance_of (4.04%) |
| 6 | fs_set_named_after_own_miss (1.30%) | fs_call_scalar1 (3.31%) | fs_call_scalar1 (3.51%) |
| 7 | fs_call_scalar1 (1.09%) | variablemap_get (2.85%) | get_variable_slow (3.13%) |
| 8 | fs_intrinsic_pop_0 (1.07%) | get_variable (2.77%) | fs_read_method_at (2.94%) |
| 9 | fs_compact_store (1.05%) | fs_read_named_property_miss (2.54%) | fs_scalar_fallback (2.89%) |
| 10 | fs_call_scalar3 (1.04%) | fs_scalar_body_Array_isArray (2.05%) | variablemap_get (2.56%) |

Uglify/Terser: `fs_instance_of_object` plus `instance_of` are the first runtime target. Its constructor PropertyMap is already guarded before it calls `fs_inherits_function_has_instance`, which reloads/rechecks that same map. Investigate reusing that stable proof without caching or skipping observable @@hasInstance/prototype behavior.
Prettier: strict_equal and property walks lead; coordinate shared property/call work through this doc. No changes in those helpers yet.
zoo-perf coordination: Uglify’s setup is ~9.56G instructions and ~193 dynamic Function constructors. Keep compiler/eval work in that lane; the steady-state target here is runtime helpers.

## Fast loop

Use scripts/runtime-loop.sh --bench-workloads tooling-uglify,tooling-prettier,tooling-terser --label LABEL --reps 2. This retains the legacy default for other lanes.
The selected matrix has 13 scripts: three fixed workloads plus three zero-iteration controls, six Zoo gate kernels and startup. Setup/check and async completion are preserved; timing/JSON output is replaced by deterministic digest output for entry-counter comparison.
Target kernel rows subtract setup instructions and divide by each manifest’s iteration count. Receipt identity includes the selected input bytes, so target sets do not overwrite the legacy main receipt; changed inputs suppress previous deltas.
Source-edit build checks and baseline SHA receipts remain enabled. Existing runtime-loop/release guest Wasm/native equivalence is verified for the numeric matrix (20 units / 38 native sections); no host-profile process-count comparisons are mixed.
Scratch: target/tooling-baseline/sb.json, *-profile.md and per-target/profile/symbols.json; target/runtime-loop-work/tooling-base/.

## Retained numeric batch

ef93eaa3: zero-mask magnitude tests (-0.0506% isolated matrix). 5c9f64fb: direct nullable/immediate truthiness (-0.1985%). c39588f3: unsigned Number comparison (-0.0181%). Combined 221.740368 -> 221.148198G (-0.2671%); runtime native text -28 KiB, cwasm -32 KiB, Wasm +8 B.
474 library tests pass, 22 ignored; six whole-module variants; threshold-2 corpus eight variants / 42 entries / 22 compilations; inf corpus eight variants / 2,102 entries / zero compilations. No failures or Test262 runs.
Startup effectively unchanged; no RSS win. Isolated page RSS +200 KiB, sampled private +148 KiB, faults +2 (noise). Last repeated page F/Q RSS ~64/35 MiB. Full numeric results are in commit 594c4b52’s version of this document.
Tooling commits 2bd37564 and 2a4245b1 add diagnostic truthiness bins, guard source snapshots and preserve baseline identity. No runtime roots/caches added.

## Checks and remaining work

Initial standard-harness baseline and the 13-script loop pass. Next: optimize the profiled helper, compare all three kernels and six Zoo gates, add focused semantics coverage, retain only measured wins. Handoff stays under 150 lines.
No merges, pushes, protected-file edits or Wasmtime edits. agents.py check and Python syntax checks pass.

## Numeric batch Zoo scores (three repetitions, locked CPU 14; shared host)

| Score | Ferroscript | QuickJS-NG | F/Q |
| --- | ---: | ---: | ---: |
| Richards | 1125 | 697 | 1.61 |
| DeltaBlue | 1222 | 645 | 1.89 |
| Crypto | 2453 | 1037 | 2.37 |
| RayTrace | 2687 | 1828 | 1.47 |
| EarleyBoyer | 5093 | 1577 | 3.23 |
| RegExp | 793 | 320 | 2.48 |
| Splay | 2706 | 1111 | 2.44 |
| SplayLatency | 2931 | 3449 | 0.85 |
| NavierStokes | 1773 | 805 | 2.20 |
| PdfJS | 3334 | 2571 | 1.30 |
| Mandreel | 923 | 919 | 1.00 |
| MandreelLatency | 7101 | 4655 | 1.53 |
| Gameboy | 8690 | 7674 | 1.13 |
| CodeLoad | 326 | 18499 | 0.02 |
| Box2D | 5169 | 4635 | 1.12 |
| zlib | 2535 | 2232 | 1.14 |
| Typescript | 25665 | 14075 | 1.82 |

## Earlier function-call lane measurements
### Previous Zoo sample and allocation history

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

## Function-call lane follow-up (6d4e075b)

Final 20-workload instruction-event matrix for the call lane; same fixed-work
inputs as the first matrix. Samples estimate self instructions, not call counts.
Known-count call drivers and exact deltas are in [runtime-calls.md](runtime-calls.md).

This session: 267.03599 -> 266.90177G process instructions (-0.050%) with the
same runtime-loop host profile. Final release vs frozen 3759cba8: 265.81077 ->
265.07896G (-0.275%), including prior work. Runtime-loop/release runtime Wasm and
native hashes match; their host-process counts must not be compared directly.
Bound scalar targets save 258–442 instructions/call; four-argument entries 3–7;
construction ~6, with its helper frame 144 -> 128 B and code 2,222 -> 1,566 B.
Wide bound fallbacks cost 25–31 extra instructions/call. Total native text +0.095%.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 10.11% | 24,015,121,388 | N/A | N/A |
| fs_get_numeric_index | 6.09% | 14,473,635,734 | N/A | N/A |
| get_variable | 4.69% | 11,133,827,848 | N/A | N/A |
| fs_typedarray_get_f64_fast | 4.66% | 11,082,333,921 | N/A | N/A |
| fs_bit_or | 3.69% | 8,772,616,583 | N/A | N/A |
| get_property_or_array_value | 3.45% | 8,193,223,543 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.33% | 7,916,658,293 | N/A | N/A |
| fs_box_number | 3.20% | 7,612,087,632 | N/A | N/A |
| fs_read_named_property_at | 2.90% | 6,881,004,738 | N/A | N/A |
| fs_set_numeric_index | 2.50% | 5,947,268,107 | N/A | N/A |
| fs_set_numeric_number | 2.03% | 4,831,425,800 | N/A | N/A |
| add | 1.73% | 4,101,952,109 | N/A | N/A |
| fs_element_split_index | 1.69% | 4,009,293,275 | N/A | N/A |
| cast_ref_to_i32_bool | 1.13% | 2,678,440,825 | N/A | N/A |
| set_property_value_at | 1.04% | 2,482,441,445 | N/A | N/A |
| fs_bit_shl | 0.88% | 2,093,253,520 | N/A | N/A |
| fs_pair_add_rn_split | 0.82% | 1,936,659,777 | N/A | N/A |
| fs_lazy_value | 0.72% | 1,716,684,535 | N/A | N/A |
| set_property_or_array_value | 0.63% | 1,495,090,905 | N/A | N/A |
| fs_read_method_at | 0.61% | 1,447,806,584 | N/A | N/A |
| fs_call_scalar1_split | 0.60% | 1,419,816,443 | N/A | N/A |
| fs_property_split_at | 0.55% | 1,312,955,220 | N/A | N/A |
| fs_bit_ushr | 0.54% | 1,281,818,535 | N/A | N/A |
| loose_equal | 0.50% | 1,177,801,511 | N/A | N/A |
| fs_string_write | 0.48% | 1,130,591,388 | N/A | N/A |
| fs_is_uint8array | 0.39% | 922,721,955 | N/A | N/A |
| fs_pair_add_ns_split | 0.39% | 917,753,928 | N/A | N/A |
| IsLessThan | 0.38% | 894,847,900 | N/A | N/A |
| fs_pair_add_ln_split | 0.38% | 893,387,089 | N/A | N/A |
| fs_read_named_property_miss | 0.37% | 888,140,057 | N/A | N/A |
| fs_call_scalar0 | 0.37% | 877,610,135 | N/A | N/A |
| set_property_value_miss | 0.36% | 859,669,685 | N/A | N/A |
| is_null_or_undefined | 0.36% | 855,959,596 | N/A | N/A |
| fs_call_scalar1 | 0.33% | 785,248,581 | N/A | N/A |
| fs_lazy_box | 0.32% | 759,438,715 | N/A | N/A |
| fs_bit_and | 0.31% | 734,053,207 | N/A | N/A |
| fs_pair_add_nr_split | 0.31% | 732,613,606 | N/A | N/A |
| fs_pair_local_box | 0.28% | 665,845,107 | N/A | N/A |
| fs_pair_add_rr_split | 0.28% | 656,053,734 | N/A | N/A |
| ToNumber | 0.26% | 610,547,085 | N/A | N/A |
| ToPrimitive | 0.23% | 543,379,417 | N/A | N/A |
| fs_bitwise | 0.20% | 483,210,549 | N/A | N/A |
| ToNumeric | 0.20% | 474,616,322 | N/A | N/A |
| fs_pair_add_lr_split | 0.19% | 458,873,383 | N/A | N/A |
| strict_equal | 0.19% | 443,129,733 | N/A | N/A |
| fs_bit_shr | 0.18% | 437,819,639 | N/A | N/A |
| fs_call_scalar | 0.18% | 435,930,890 | N/A | N/A |
| sub | 0.18% | 433,463,524 | N/A | N/A |
| is_false | 0.17% | 396,795,116 | N/A | N/A |
| fs_compact_append | 0.16% | 389,968,670 | N/A | N/A |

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
## Allocation padding, static hints and growth guard (e4738c60, 62a6f726, 22ff786f)

Final isolated runtime-loop comparison starts at 928f8b00. Runtime/units primed
untimed; two counts per case. Release has three counts. CPUs 20–29. Main frozen
CLI SHA256 7093ff1356d68339. Release vs main includes previously integrated changes.

| Workload | Initial G | Final G | Isolated | Release G | Main G |
| --- | ---: | ---: | ---: | ---: | ---: |
| box2d | 1.927441 | 1.927442 | +0.000% | 1.917733 | 1.940248 |
| code-load | 5.751668 | 5.768490 | +0.292% | 5.332455 | 5.328202 |
| crypto | 1.103250 | 1.103256 | +0.001% | 1.100117 | 1.144660 |
| deltablue | 1.454866 | 1.454869 | +0.000% | 1.452639 | 1.475802 |
| earley-boyer | 1.150355 | 1.150361 | +0.000% | 1.142018 | 1.149370 |
| gbemu | 9.466684 | 9.466768 | +0.001% | 9.438452 | 9.659134 |
| mandreel | 59.008763 | 59.008724 | -0.000% | 58.822681 | 61.061862 |
| navier-stokes | 1.986526 | 1.986528 | +0.000% | 1.984610 | 2.136530 |
| pdfjs | 3.836520 | 3.837534 | +0.026% | 3.640426 | 3.748433 |
| raytrace | 1.495709 | 1.495715 | +0.000% | 1.493300 | 1.527486 |
| regexp | 4.398672 | 4.398673 | +0.000% | 4.392762 | 4.443296 |
| richards | 1.203159 | 1.203163 | +0.000% | 1.201299 | 1.215171 |
| splay | 3.956543 | 3.947623 | -0.225% | 3.946341 | 4.015661 |
| typescript | 17.565440 | 17.565032 | -0.002% | 17.477161 | 17.604661 |
| zlib | 138.212928 | 138.215191 | +0.002% | 137.467144 | 148.022877 |
| plb-binarytrees | 0.173009 | 0.171728 | -0.740% | 0.170859 | 0.172822 |
| plb-nbody | 0.413867 | 0.413870 | +0.001% | 0.413013 | 0.419078 |
| plb-spectral-norm | 0.375589 | 0.375588 | -0.000% | 0.374471 | 0.384924 |
| page | 0.441211 | 0.443413 | +0.499% | 0.338039 | 0.343447 |
| startup | 0.026716 | 0.026752 | +0.138% | 0.026065 | 0.026071 |

Aggregate isolated instructions: 253.948918 -> 253.960719G (+0.0046%).
10,000 held three-field objects + append: 56,328 -> 46,328 allocations; live
1,396,208 -> 1,316,208 bytes, same 35,503 live objects. 200,000 objects: -5.14%
instructions, -11.15% faults; median RSS 45.3 -> 42.5 MiB is within host RSS noise.
Final fast padding is limited to widths 1/3; width 5 keeps old later growth.
Splay census 5,129,726 -> 5,129,689 allocations, same 340,160 live bytes;
binarytrees10 unchanged 347,191 / 238,920. See runtime-alloc.md for cost audit.

### Previous top 50 runtime helpers

Self instruction estimates from period-weighted samples; guest share denominator
includes runtime and program. Call counts are unavailable (N/A).

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 8.38% | 18,796,467,445 | N/A | N/A |
| fs_get_numeric_index | 6.11% | 13,695,840,558 | N/A | N/A |
| get_variable | 5.51% | 12,347,046,485 | N/A | N/A |
| fs_box_number | 4.30% | 9,644,632,189 | N/A | N/A |
| get_property_or_array_value | 3.39% | 7,600,108,188 | N/A | N/A |
| fs_set_numeric_number | 3.26% | 7,318,107,194 | N/A | N/A |
| fs_typedarray_get_f64_fast | 3.21% | 7,189,604,967 | N/A | N/A |
| fs_bit_or | 3.12% | 7,005,352,245 | N/A | N/A |
| fs_read_named_property_at | 3.07% | 6,892,433,479 | N/A | N/A |
| fs_typedarray_set_f64_fast | 2.47% | 5,542,472,738 | N/A | N/A |
| fs_set_numeric_index | 2.32% | 5,203,845,008 | N/A | N/A |
| fs_element_split_index | 2.14% | 4,808,768,484 | N/A | N/A |
| add | 1.38% | 3,085,777,658 | N/A | N/A |
| cast_ref_to_i32_bool | 1.02% | 2,279,501,103 | N/A | N/A |
| set_property_value_at | 1.00% | 2,240,004,599 | N/A | N/A |
| fs_lazy_value | 0.88% | 1,973,005,263 | N/A | N/A |
| fs_pair_add_rn_split | 0.81% | 1,826,919,781 | N/A | N/A |
| fs_read_method_at | 0.79% | 1,762,128,745 | N/A | N/A |
| is_null_or_undefined | 0.70% | 1,561,073,997 | N/A | N/A |
| fs_call_scalar1_split | 0.67% | 1,505,486,438 | N/A | N/A |
| fs_property_split_at | 0.59% | 1,331,563,172 | N/A | N/A |
| fs_pair_add_ns_split | 0.57% | 1,286,803,541 | N/A | N/A |
| fs_bit_ushr | 0.57% | 1,284,967,621 | N/A | N/A |
| set_property_or_array_value | 0.54% | 1,205,106,330 | N/A | N/A |
| loose_equal | 0.49% | 1,101,427,867 | N/A | N/A |
| fs_string_write | 0.48% | 1,075,375,596 | N/A | N/A |
| set_property_value_miss | 0.47% | 1,044,842,960 | N/A | N/A |
| fs_bit_shl | 0.42% | 939,530,620 | N/A | N/A |
| fs_pair_local_box | 0.41% | 911,426,137 | N/A | N/A |
| fs_call_scalar0 | 0.40% | 907,040,483 | N/A | N/A |
| fs_read_named_property_miss | 0.35% | 789,743,892 | N/A | N/A |
| IsLessThan | 0.34% | 770,351,951 | N/A | N/A |
| fs_pair_add_rr_split | 0.34% | 762,720,110 | N/A | N/A |
| fs_call_scalar1 | 0.31% | 693,606,354 | N/A | N/A |
| fs_lazy_box | 0.29% | 659,978,572 | N/A | N/A |
| fs_is_uint8array | 0.29% | 654,414,912 | N/A | N/A |
| fs_pair_add_ln_split | 0.28% | 623,612,875 | N/A | N/A |
| fs_bitwise | 0.27% | 608,350,864 | N/A | N/A |
| is_primitive | 0.27% | 600,462,307 | N/A | N/A |
| fs_call_scalar3 | 0.27% | 599,313,501 | N/A | N/A |
| sub | 0.27% | 598,696,964 | N/A | N/A |
| ToNumeric | 0.25% | 553,960,295 | N/A | N/A |
| fs_pair_add_nr_split | 0.24% | 545,949,145 | N/A | N/A |
| fs_bit_and | 0.24% | 533,430,260 | N/A | N/A |
| fs_call_scalar | 0.22% | 498,183,379 | N/A | N/A |
| fs_scalar_fallback | 0.19% | 422,909,348 | N/A | N/A |
| fs_pair_mul_rr_split | 0.18% | 400,625,510 | N/A | N/A |
| ToNumber | 0.18% | 398,187,223 | N/A | N/A |
| ToPrimitive | 0.17% | 384,607,394 | N/A | N/A |
| fs_get_property_value_walk | 0.16% | 359,133,917 | N/A | N/A |

### Zoo wall scores (before allocation-only growth guard)

Three alternating measured runs after priming, CPU 14 lease, shared host.
Fixed-work instruction counts for final HEAD are above. These wall results
do not settle the 5% score condition; no exception is requested.

| Score | Frozen main | Candidate | Change |
| --- | ---: | ---: | ---: |
| Richards | 498 | 527 | +5.82% |
| DeltaBlue | 1884 | 1848 | -1.91% |
| Crypto | 2058 | 1467 | -28.72% |
| RayTrace | 3780 | 3872 | +2.43% |
| EarleyBoyer | 6357 | 6235 | -1.92% |
| RegExp | 836 | 830 | -0.72% |
| Splay | 5730 | 6104 | +6.53% |
| SplayLatency | 4189 | 4521 | +7.93% |
| NavierStokes | 5025 | 5436 | +8.18% |
| PdfJS | 6795 | 6756 | -0.57% |
| Mandreel | 659 | 790 | +19.88% |
| MandreelLatency | 5332 | 6334 | +18.79% |
| Gameboy | 7966 | 8018 | +0.65% |
| CodeLoad | 354 | 371 | +4.80% |
| Box2D | 5611 | 5741 | +2.32% |
| zlib | 1396 | 1711 | +22.56% |
| Typescript | 8796 | 9044 | +2.82% |

Wall geomean change: +3.41%.
Final seven-run CPU-14 Ferroscript/QuickJS comparison:

| Workload | Wall s F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: | ---: |
| prepare base.js | 0.119 / 0.153 | 60.7 / 34.9 | 9906 / 8630 |
| prepare typescript.js | 0.211 / 0.241 | 81.8 / 66.2 | 17136 / 16665 |
| page (prepare + run) | 0.154 / 0.164 | 68.8 / 35.1 | 11236 / 8681 |

Current native runtime text: 8,593,408 bytes; cwasm 12,275,808; raw Wasm
1,571,461. Relative to session start: +8,192 / +8,192 / +1,013 bytes.
fs_new_literal shrinks 201 bytes and removes all five imul-by-31 instructions.
Final iteration/release runtime and 20 common unit Wasm files match exactly.
Preparation and private-memory samples: see artifacts under target/runtime-loop-work/.
469 lib tests pass before final guard; six focused whole-module variants pass after
guard; threshold-2 corpus four cases/14 compilations and inf six cases pass.
No Test262, merge/rebase, stash, push or protected edits. agents.py check passes.

### Final direct QuickJS instruction comparison

Three counts, CPU 28, source-cold page with ready runtime/engines; no timing lock.

| Workload | Ferroscript G | QuickJS-NG G | F RSS MiB | Q RSS MiB | F / Q faults |
| --- | ---: | ---: | ---: | ---: | ---: |
| base | 0.933758 | 1.617490 | 57.3 | 35.0 | 9946 / 8558 |
| typescript | 1.351099 | 2.292390 | 77.9 | 66.3 | 17035 / 16593 |
| page | 1.148885 | 1.657001 | 64.3 | 35.1 | 11319 / 8606 |

Final source-cold page, three samples, frozen main / candidate:
- before: least RSS 63.89 MiB; median faults 11380; least sampled peak private 61.89 MiB.
- after: least RSS 63.91 MiB; median faults 11390; least sampled peak private 61.96 MiB.

Page memory is flat; sampled private bytes include clean mappings and depend on
other processes sharing the files. Do not attribute earlier private-byte swings
to the allocation changes. Final native equivalence: 38 shared unit text sections, zero mismatches.

## Allocation session: 4d2fe2da and 40004c75

Two retained changes: initialize small application array literals once; share the
existing empty primitive only for empty template results. See runtime-alloc.md for
ownership, allocations, correctness, rejected experiments and memory limits.

Own initial/final runtime-loop profiles; runtimes primed untimed, CPUs 20–29,
two exact process instruction counts. Release vs frozen main includes inherited
changes and is not an isolated lane delta. Main CLI SHA256 prefix 7093ff1356d68339.
All 15 available Zoo drivers, three PLB kernels, page and startup complete.

| Workload | Initial G | Final G | Isolated change | Release G | Main G | Release/main |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| box2d | 1.956486 | 1.956489 | +0.000% | 1.917207 | 1.940248 | -1.188% |
| code-load | 5.760981 | 5.807392 | +0.806% | 5.366291 | 5.328202 | +0.715% |
| crypto | 1.103418 | 1.103669 | +0.023% | 1.100223 | 1.144660 | -3.882% |
| deltablue | 1.457483 | 1.457493 | +0.001% | 1.452529 | 1.475802 | -1.577% |
| earley-boyer | 1.241626 | 1.241657 | +0.002% | 1.141422 | 1.149370 | -0.691% |
| gbemu | 9.533152 | 9.533179 | +0.000% | 9.430576 | 9.659134 | -2.366% |
| mandreel | 58.068822 | 58.068864 | +0.000% | 58.026812 | 61.061862 | -4.970% |
| navier-stokes | 1.981251 | 1.981260 | +0.000% | 1.981663 | 2.136530 | -7.249% |
| pdfjs | 3.930178 | 3.928223 | -0.050% | 3.634556 | 3.748433 | -3.038% |
| raytrace | 1.495211 | 1.495215 | +0.000% | 1.493387 | 1.527486 | -2.232% |
| regexp | 4.413283 | 4.413274 | -0.000% | 4.392140 | 4.443296 | -1.151% |
| richards | 1.203554 | 1.203568 | +0.001% | 1.200915 | 1.215171 | -1.173% |
| splay | 4.794504 | 4.750276 | -0.922% | 3.895566 | 4.015661 | -2.991% |
| typescript | 18.372312 | 18.372472 | +0.001% | 17.470889 | 17.604661 | -0.760% |
| zlib | 137.000955 | 137.008679 | +0.006% | 136.465589 | 148.022877 | -7.808% |
| plb-binarytrees | 0.173922 | 0.173930 | +0.004% | 0.170913 | 0.172822 | -1.105% |
| plb-nbody | 0.414013 | 0.414021 | +0.002% | 0.413080 | 0.419078 | -1.431% |
| plb-spectral-norm | 0.375643 | 0.375659 | +0.004% | 0.374495 | 0.384924 | -2.709% |
| page | 0.450108 | 0.445908 | -0.933% | 0.337848 | 0.343447 | -1.630% |
| startup | 0.026824 | 0.026854 | +0.114% | 0.026126 | 0.026071 | +0.209% |

### Current top 50 runtime helpers

Period-weighted self-instruction samples; denominator includes runtime and program.
Call counts and instructions/call are unavailable from sampling.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_get_numeric_index | 8.85% | 19,676,828,832 | N/A | N/A |
| get_variable | 4.92% | 10,937,034,001 | N/A | N/A |
| fs_box_number | 3.58% | 7,958,065,756 | N/A | N/A |
| get_property_or_array_value | 3.24% | 7,205,009,757 | N/A | N/A |
| fs_bit_or | 2.97% | 6,604,376,862 | N/A | N/A |
| fs_typedarray_set_f64_fast | 2.82% | 6,278,732,895 | N/A | N/A |
| fs_read_named_property_at | 2.66% | 5,911,769,532 | N/A | N/A |
| fs_set_numeric_number | 2.51% | 5,581,278,636 | N/A | N/A |
| fs_set_numeric_index | 2.20% | 4,900,058,056 | N/A | N/A |
| add | 2.05% | 4,566,392,579 | N/A | N/A |
| fs_element_split_index | 1.74% | 3,866,430,224 | N/A | N/A |
| fs_typedarray_get_f64_fast | 1.72% | 3,835,309,532 | N/A | N/A |
| set_property_value_at | 1.20% | 2,670,869,270 | N/A | N/A |
| fs_pair_add_rn_split | 1.19% | 2,653,919,415 | N/A | N/A |
| cast_ref_to_i32_bool | 1.11% | 2,472,965,122 | N/A | N/A |
| fs_read_method_at | 0.70% | 1,560,705,767 | N/A | N/A |
| fs_bit_shl | 0.67% | 1,494,659,903 | N/A | N/A |
| fs_call_scalar1_split | 0.64% | 1,427,163,627 | N/A | N/A |
| fs_bit_ushr | 0.62% | 1,388,386,127 | N/A | N/A |
| fs_lazy_value | 0.60% | 1,337,467,210 | N/A | N/A |
| fs_property_split_at | 0.59% | 1,319,825,483 | N/A | N/A |
| fs_string_write | 0.55% | 1,222,485,394 | N/A | N/A |
| fs_is_uint8array | 0.49% | 1,098,724,548 | N/A | N/A |
| loose_equal | 0.47% | 1,048,510,455 | N/A | N/A |
| set_property_or_array_value | 0.46% | 1,021,765,690 | N/A | N/A |
| is_null_or_undefined | 0.42% | 925,573,272 | N/A | N/A |
| IsLessThan | 0.41% | 905,833,202 | N/A | N/A |
| fs_pair_add_nr_split | 0.40% | 889,686,267 | N/A | N/A |
| set_property_value_miss | 0.39% | 867,263,704 | N/A | N/A |
| fs_read_named_property_miss | 0.38% | 844,189,341 | N/A | N/A |
| fs_call_scalar0 | 0.35% | 783,389,571 | N/A | N/A |
| ToPrimitive | 0.35% | 773,396,300 | N/A | N/A |
| fs_pair_add_ns_split | 0.33% | 740,798,797 | N/A | N/A |
| fs_call_scalar1 | 0.32% | 712,067,612 | N/A | N/A |
| fs_pair_local_box | 0.32% | 706,338,091 | N/A | N/A |
| fs_lazy_box | 0.32% | 702,522,390 | N/A | N/A |
| fs_pair_add_ln_split | 0.30% | 665,117,201 | N/A | N/A |
| fs_pair_add_rr_split | 0.28% | 616,721,523 | N/A | N/A |
| ToNumber | 0.28% | 611,817,361 | N/A | N/A |
| fs_bit_and | 0.27% | 592,765,155 | N/A | N/A |
| fs_bitwise | 0.24% | 527,558,264 | N/A | N/A |
| fs_call_scalar3 | 0.24% | 524,702,366 | N/A | N/A |
| ToNumeric | 0.22% | 478,166,042 | N/A | N/A |
| sub | 0.19% | 429,354,754 | N/A | N/A |
| fs_call_scalar | 0.19% | 418,862,895 | N/A | N/A |
| fs_pair_mul_rr_split | 0.19% | 417,772,320 | N/A | N/A |
| is_primitive | 0.18% | 401,795,522 | N/A | N/A |
| fs_pair_add_lr_split | 0.18% | 393,849,926 | N/A | N/A |
| fs_call_scalar2 | 0.18% | 391,473,064 | N/A | N/A |
| fs_compact_append | 0.15% | 342,720,007 | N/A | N/A |

Array literals keep two allocations and their old capacities; Splay census stays
5,129,689 allocations / 340,160 live bytes and binarytrees10 stays 347,191 /
238,920. 10,000 held empty templates remove 10,000 allocations and 320,000 live
bytes. No cache/root is added; other empty constructor paths remain unchanged.

Runtime Wasm and native text agree across iteration and release builds. Three
representative unit Wasm files (Splay, binarytrees, new regression) also agree.
Runtime raw Wasm +9 bytes, native text unchanged, serialized runtime +4,320 bytes.

Final instruction head-to-head, runtime primed; process instructions, least RSS,
median faults, three repetitions on CPU 28. These are not wall-time measurements.

| Workload | Instructions G F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| base | 0.9338 / 1.6175 | 55.3 / 35.0 | 9941 / 8558 |
| typescript | 1.3519 / 2.2924 | 77.0 / 66.2 | 17155 / 16597 |
| page | 1.1532 / 1.6570 | 63.5 / 35.0 | 11311 / 8610 |

Final wall/cycle/Zoo wall scores were not obtained: both allowed quiet cores
remained leased. The earlier alloc-session-quiet scores belong to the rejected
broad-pooling prototype and are not shipping evidence. Zlib completes the full
fixed-work instruction matrix; its multi-minute timed samples were stopped.
All matrix counts, priming records and raw profiles: alloc-empty-templates and
alloc-session-final-release. Final instruction head-to-head: alloc-template-head.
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
## Runtime arrays: numeric misses and loaded cells

8095d7e8 / ea794925 / 040e0b23: boxed Array misses reuse the prototype guard; proven-index split/int32 reads return missing results inline and reuse loaded cells.
Combined micros: hole-to-int32 -23.7–23.9%, out-of-range int32 -30.9%, object-cell arithmetic -1.2%; populated controls within 0.10%.
Key readers stay compact after native inspection found a saved-register cost (Crypto +0.50%); the final control returns to baseline.
Release/main fixed matrix 246.024883→232.313116G (-5.573%), including inherited changes; no broad lane-only gain claimed.
Core Wasm +110 B, native text/cwasm size unchanged; nine native packages and four shared units match loop/release. No new guest state; no RSS win established.
473 library tests plus both focused module configurations and both linked corpora pass. No Test262 runner/suite invoked.
[Runtime arrays report](runtime-arrays.md) contains the full matrix, top 50 with entry bounds, page/preparation/memory receipts and Zoo scores.

ee1055b7: fixed GC byte-view reads/writes validate one immutable end offset. Micros save three instructions/access (0.24–0.27%); isolated 20-case matrix is flat (-0.002%), Gameboy -0.125%, PdfJS -0.082%. Get/set native code -19/-16 B; raw Wasm -14 B, native pages/cwasm size unchanged. 474 library tests and focused module/tiered/independent checks pass; no RSS win and no Test262. Updated release/main and QuickJS receipts are in the lane report.

## Allocation follow-up: substring copies

After merge 7c84daa1, keep only copies of at most four units inline in
fs_string_substring, matching fs_string_write. Runtime-loop baseline/current:
alloc-current-baseline / alloc-substring-bulk, ready runtimes, two counts on
CPUs 20–29. RegExp 4.416642 -> 4.397804G (-0.4265%); 20-case aggregate
252.152750 -> 252.128440G (-0.00964%). Page -0.60% is scheduler-sensitive;
Splay +0.012%, startup -0.126%. Native text and serialized/raw runtime sizes
are unchanged. 100k ASCII slices of 5/8/16 units save 5.78/11.96/24.92%
instructions; 2/4/17+ units are flat. Allocations and backing sizes unchanged.
Linked and tiered CLI copy-range/small-slice regressions pass; Cargo regression
is queued behind shared unit slots. No Test262. Follow-up: runtime-alloc.md.

Small-slice follow-up: share one-byte arrays when their capacity fits the exact
copy's eight-byte allocation bucket. This adds no retained backing bytes over
copying and preserves owner/view immutability. alloc-small-slices versus
alloc-substring-bulk: matrix +0.00249%, Splay -0.0002%, page +0.19%, startup
+0.03%; CodeLoad +0.19% includes dynamic compilation. 100k held slices from
3/5/7/13-unit sources save 4.28/6.39/4.78/4.05% instructions. Nonmatching slices
cost 0.1–0.2% more. 10k held matching slices remove exactly 10k allocations and
240–320k live bytes; nonmatching widths and binarytrees are unchanged. Splay
removes 18 allocations with unchanged live bytes. Iteration process RSS rises
~4–5 MiB despite lower faults; this is not evidence of a whole-process RSS win.
Native text/cwasm sizes are unchanged; portable Wasm +41 B. Six threshold-2
encode-checked cases pass (18 interpreter entries, six compiled bodies).

Interned-name follow-up: fs_string_compact reuses a padded/view string when
its backing occupies the same GC allocation bucket as an exact copy; exact
strings retain their previous early return. alloc-intern-padding versus
alloc-small-slices: matrix -0.00096%, native text/cwasm unchanged, raw Wasm
+42 B. Whole-module 10k held objects with padded six-unit names remove 20k
allocations / 560k live bytes; 71-unit view names remove 20k / 1.2M live bytes.
Normal CLI names above 64 units exercise the same map-local interner. Five
counts at 50k objects: ASCII 71 units -0.25%, wide 71 units +2.35%, wide 127
units -16.64%. Matching faults fall 28–50%; adjacent nonmatching cases add
0.3–0.5% instructions. Samples attribute the wide-71 regression to GC host
work (+27M sampled) despite lower guest work (-19M); heap policy cliffs remain.
Splay/binarytrees/page allocation totals are unchanged by this helper change;
page live bytes +8 B. Expanded whole-module regressions pass both variants;
six independently linked inf cases pass. No new cache, root or larger backing.

Leading-wide UTF-16 follow-up: skip the speculative byte array when the first
unit already proves wide storage is required. alloc-wide-memory versus
alloc-intern-padding: matrix +0.00401%, startup +0.086%; native text/cwasm
unchanged, raw Wasm +55 B. At 50k static slices, lengths 2/8/32/128/512 save
8.70/15.19/29.48/44.16/51.31% instructions; ASCII/late-wide cases add 0.05–0.82%.
10k held wide results remove exactly 10k temporary byte arrays; live data is
unchanged after GC. Page removes one allocation; Splay/binarytrees unchanged.
Eight encode-checked threshold-2 cases pass after correcting a new test's
clamped-slice expectations. Full lib before this helper: 474 pass / 22 ignored.

First-unit follow-up: retain the leading-width probe in `bits`, store it once,
and start the byte loop at unit one. This removes the duplicate first load and
improves register allocation in the inlined copy loops: byte loop 24 -> 23
assembly lines, wide loop 20 -> 18 (fewer stack reloads). Helper native size
+18 B; total native text/cwasm unchanged; portable Wasm +27 B. At 50k calls,
ASCII lengths 2/8/32/128/512 improve another 0.76/1.08/1.89/3.06/3.79%; leading
wide improves 0.57/1.28/3.30/6.49/8.71%; late-wide improves 1.06–6.38%.
Matching-profile selection: RegExp -0.064%, PDF.js -0.004%, Splay +0.012%, page
-0.193%, startup -0.112%. All eight focused whole-module variants pass. Allocation
counts, copy bounds, fallback decisions and retained sizes are unchanged.

## Allocation release batch at e09babff

All five helper changes are isolated against merge 7c84daa1 in matching
runtime-loop hosts; final release also compares with frozen main SHA256 prefix
7093ff1356d68339. Runtimes are prepared untimed; units are warm for this matrix.
Exact whole-process instructions; shared host, CPUs 20–29, two counts each.

| Workload | Own baseline G | Final fast G | Isolated change | Main release G | Final release G | Release/main |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| box2d | 1.954264 | 1.954246 | -0.001% | 1.940248 | 1.911826 | -1.465% |
| code-load | 5.794336 | 5.793563 | -0.013% | 5.328202 | 5.358670 | +0.572% |
| crypto | 1.102802 | 1.102804 | +0.000% | 1.144660 | 1.099350 | -3.958% |
| deltablue | 1.459266 | 1.459262 | -0.000% | 1.475802 | 1.454301 | -1.457% |
| earley-boyer | 1.229512 | 1.229518 | +0.001% | 1.149370 | 1.138675 | -0.930% |
| gbemu | 9.411910 | 9.411907 | -0.000% | 9.659134 | 9.324070 | -3.469% |
| mandreel | 57.981444 | 57.981456 | +0.000% | 61.061862 | 57.934254 | -5.122% |
| navier-stokes | 1.981337 | 1.981336 | -0.000% | 2.136530 | 1.981658 | -7.249% |
| pdfjs | 3.938262 | 3.938151 | -0.003% | 3.748433 | 3.640884 | -2.869% |
| raytrace | 1.486486 | 1.486483 | -0.000% | 1.527486 | 1.484561 | -2.810% |
| regexp | 4.416642 | 4.394414 | -0.503% | 4.443296 | 4.374160 | -1.556% |
| richards | 1.201156 | 1.201142 | -0.001% | 1.215171 | 1.198481 | -1.374% |
| splay | 4.983154 | 4.983741 | +0.012% | 4.015661 | 4.170037 | +3.844% |
| typescript | 18.508598 | 18.507477 | -0.006% | 17.604661 | 17.593771 | -0.062% |
| zlib | 135.265771 | 135.267908 | +0.002% | 148.022877 | 134.641621 | -9.040% |
| plb-binarytrees | 0.173706 | 0.173702 | -0.002% | 0.172822 | 0.170738 | -1.206% |
| plb-nbody | 0.413656 | 0.413646 | -0.002% | 0.419078 | 0.412667 | -1.530% |
| plb-spectral-norm | 0.375697 | 0.375687 | -0.002% | 0.384924 | 0.374543 | -2.697% |
| page | 0.447867 | 0.447741 | -0.028% | 0.343447 | 0.340550 | -0.844% |
| startup | 0.026887 | 0.026845 | -0.157% | 0.026071 | 0.026156 | +0.325% |

Aggregate isolated: 252.152750 -> 252.131031G (-0.00861%).
Release/main: 265.819736 -> 248.630975G (-6.466%); includes inherited changes.
Native text 8,589,312 B and cwasm 12,272,208 B stay unchanged across this batch.
Raw runtime Wasm 1,572,280 -> 1,572,445 B (+165 B). Runtime Wasm/native text match
iteration/release. Earlier final-four build also matched all 20 common unit Wasm
files and 38 native unit text sections; the final-five unit comparison is separate.

### Current allocation-batch top 50

Sampled native self instructions, including inlined code. Entry counts are
logical lower bounds from a separate instrumented run. 19/20 workload coverage:
spectral-norm lacks diagnostic SharedArrayBuffer support; the normal CLI passes.
Generated dynamic-unit-local helper entries are uninstrumented. Zero entries
mean unavailable, not unused. Share denominator includes all guest code.

| Runtime helper | Guest share | Estimated instructions | Entry lower bound | Instructions/entry upper estimate |
| --- | ---: | ---: | ---: | ---: |
| fs_get_numeric_index | 8.59% | 18,946,760,759 | >=114,759,052 | <=165.1 |
| fs_element_int32_index | 8.25% | 18,199,129,172 | >=0 | N/A |
| get_variable | 5.53% | 12,192,365,366 | >=144,864,509 | <=84.2 |
| fs_bit_or | 3.67% | 8,083,991,271 | >=75,327,183 | <=107.3 |
| get_property_or_array_value | 3.02% | 6,663,051,391 | >=44,473,728 | <=149.8 |
| fs_box_number | 2.91% | 6,410,303,061 | >=302,621,835 | <=21.2 |
| fs_read_named_property_at | 2.85% | 6,280,342,330 | >=97,411,814 | <=64.5 |
| fs_typedarray_set_f64_fast | 2.62% | 5,787,667,351 | >=80,619,234 | <=71.8 |
| fs_set_numeric_number | 2.45% | 5,398,719,518 | >=71,374,114 | <=75.6 |
| fs_element_split_index | 1.97% | 4,348,552,610 | >=37,331,859 | <=116.5 |
| fs_set_numeric_index | 1.82% | 4,012,830,280 | >=53,018,869 | <=75.7 |
| fs_typedarray_get_f64_fast | 1.72% | 3,795,419,687 | >=45,024,048 | <=84.3 |
| add | 1.72% | 3,789,765,034 | >=65,260,888 | <=58.1 |
| cast_ref_to_i32_bool | 1.38% | 3,041,732,341 | >=86,450,107 | <=35.2 |
| set_property_value_at | 1.11% | 2,445,656,096 | >=24,326,112 | <=100.5 |
| fs_pair_add_rn_split | 0.97% | 2,129,382,045 | >=44,238,883 | <=48.1 |
| fs_call_scalar1_split | 0.83% | 1,824,912,817 | >=12,727,247 | <=143.4 |
| fs_lazy_value | 0.82% | 1,801,388,923 | >=18,910,303 | <=95.3 |
| fs_pair_add_ns_split | 0.81% | 1,779,016,964 | >=13,779,647 | <=129.1 |
| fs_read_method_at | 0.73% | 1,605,437,751 | >=16,802,257 | <=95.5 |
| fs_string_write | 0.58% | 1,283,465,933 | >=2,895,474 | <=443.3 |
| fs_bit_shl | 0.57% | 1,260,389,948 | >=14,426,851 | <=87.4 |
| fs_property_split_at | 0.50% | 1,105,795,723 | >=18,123,550 | <=61.0 |
| set_property_or_array_value | 0.48% | 1,058,679,616 | >=11,528,961 | <=91.8 |
| loose_equal | 0.45% | 995,060,660 | >=16,154,312 | <=61.6 |
| fs_pair_add_ln_split | 0.45% | 991,613,707 | >=14,994,211 | <=66.1 |
| set_property_value_miss | 0.43% | 956,211,868 | >=6,755,024 | <=141.6 |
| fs_is_uint8array | 0.41% | 908,238,044 | >=51,112,863 | <=17.8 |
| fs_pair_local_box | 0.34% | 760,292,332 | >=12,513,490 | <=60.8 |
| fs_bit_ushr | 0.34% | 739,382,457 | >=13,325,058 | <=55.5 |
| fs_call_scalar1 | 0.31% | 692,014,502 | >=5,950,602 | <=116.3 |
| fs_pair_add_rr_split | 0.30% | 661,292,032 | >=14,548,790 | <=45.5 |
| fs_pair_add_nr_split | 0.30% | 652,121,319 | >=12,738,732 | <=51.2 |
| fs_call_scalar0 | 0.29% | 642,524,746 | >=7,128,444 | <=90.1 |
| fs_read_named_property_miss | 0.29% | 639,730,333 | >=7,087,262 | <=90.3 |
| ToNumber | 0.29% | 635,381,780 | >=12,612,806 | <=50.4 |
| fs_call_scalar3 | 0.27% | 603,526,155 | >=1,365,859 | <=441.9 |
| ToPrimitive | 0.27% | 599,469,863 | >=12,300,698 | <=48.7 |
| fs_lazy_box | 0.27% | 589,661,778 | >=17,760,140 | <=33.2 |
| fs_bit_and | 0.25% | 552,393,786 | >=8,577,745 | <=64.4 |
| is_null_or_undefined | 0.25% | 542,327,571 | >=58,714,994 | <=9.2 |
| fs_scalar_fallback | 0.21% | 472,042,325 | >=1,071,766 | <=440.4 |
| is_primitive | 0.21% | 470,908,453 | >=12,803,397 | <=36.8 |
| fs_bitwise | 0.21% | 457,764,452 | >=3,786,053 | <=120.9 |
| ToNumeric | 0.21% | 455,033,435 | >=12,209,063 | <=37.3 |
| is_false | 0.18% | 395,653,495 | >=7,413,953 | <=53.4 |
| fs_pair_less_than_ne_value | 0.18% | 386,699,332 | >=3,797,953 | <=101.8 |
| fs_call_scalar2 | 0.17% | 385,236,245 | >=3,267,792 | <=117.9 |
| sub | 0.17% | 380,045,636 | >=5,080,452 | <=74.8 |
| fs_call_scalar | 0.17% | 371,827,175 | >=32,320,895 | <=11.5 |

Focused memory, guard tradeoffs, correctness and remaining work:
[runtime-alloc.md](runtime-alloc.md). Artifacts: target/runtime-loop-work/alloc-*
and the immutable binaries recorded in each results.json. No Test262 was run.

### Allocation-batch final preparation, memory and wall samples

Runtime/code equivalence and all final correctness checks pass; see runtime-alloc.md.
Ready-runtime preparation versus main: base +0.025%, TypeScript -0.016%, startup +0.095%.
Default cached cold-page sampled private peaks: 62,908 -> 64,928 KiB; a noisy ~2 MiB delta.
The own-profile isolated page remained flat (63,836 -> 63,892 KiB private).
Corrected head-to-head instructions/RSS/faults and focused memory tables are in the lane handoff.

Original Zoo suites, runtime/unit primed, three alternating samples on leased CPU 15.
Rows label the measured candidate: d5a3c653 predates only the final load reuse.
Wall samples are noisy on this shared host; original Gameboy varied 3,091–8,230
with the identical own baseline. Fixed-work instructions remain the primary speed evidence.

| Score | Main | Candidate | Change | Candidate version |
| --- | ---: | ---: | ---: | --- |
| Richards | 1940 | 1848 | -4.74% | d5a3c653 |
| DeltaBlue | 1931 | 1927 | -0.21% | d5a3c653 |
| Crypto | 2377 | 2382 | +0.21% | d5a3c653 |
| RayTrace | 3297 | 3635 | +10.25% | d5a3c653 |
| EarleyBoyer | 6325 | 6379 | +0.85% | d5a3c653 |
| RegExp | 796 | 785 | -1.38% | d5a3c653 |
| Splay | 4827 | 5623 | +16.49% | d5a3c653 |
| SplayLatency | 4062 | 5009 | +23.31% | d5a3c653 |
| NavierStokes | 5137 | 5469 | +6.46% | d5a3c653 |
| PdfJS | 7344 | 7486 | +1.93% | d5a3c653 |
| Mandreel | 725 | 685 | -5.52% | d5a3c653 |
| MandreelLatency | 5231 | 5145 | -1.64% | d5a3c653 |
| Gameboy | 4271 | 4422 | +3.54% | e09babff |
| CodeLoad | 360 | 355 | -1.39% | d5a3c653 |
| Box2D | 2974 | 2986 | +0.40% | e09babff |
| Typescript | 14529 | 17476 | +20.28% | e09babff |
| zlib | N/A | N/A | Timed sample stopped | Full fixed-work count passes |

No complete timed Zoo mean is claimed. Isolated own-profile repeats: Richards -0.05%,
Mandreel +2.35%, latency -0.70%; Gameboy median -9.64% is inconclusive given the 2.7x
baseline spread and final main repeat +3.54%. No Wasmtime/property-access change was made.

## Allocation session after defc2723: wide slices

UTF-16 substring storage now shares the source within the exact copy's physical
allocation bucket, after checking that narrowing cannot apply. Matching held
50k-slice probes save 22.9–31.0% process instructions; 10k slices remove exactly
10k arrays / 240–320k live B. Adjacent nonmatching cases add 0.16–0.17%.
The full matching-host matrix is flat: 249.5153 -> 249.5060G (-0.0037%).
Splay unchanged, RegExp +0.0089%, page -0.175%, startup -0.030%. Native text
8,572,928 B and cwasm 12,255,824 B stay unchanged; raw runtime +31 B.
Both whole-module variants and threshold-2 corpus pass. Census: Splay removes
91 arrays with identical live bytes; binarytrees unchanged. No Test262.
Receipts and remaining bounds: [runtime-alloc.md](runtime-alloc.md).

Tiny-copy follow-up: seed the first unit under the existing positive-count
guard, then copy the remaining at most three units. Four-unit byte/wide probes
save 0.55/0.45% process instructions; matching-profile Splay -0.017%, RegExp
-0.012%, TypeScript flat. Page +0.57% is within scheduling variation, startup
+0.04%. Native text/cwasm unchanged; raw runtime +36 B. No allocation or retention
change. Six focused whole-module variants pass. Receipts: alloc-s6-tiny-first.
Literal-copy caching was rejected: Splay +0.40%, short-copy probes +1–3%, despite
long-copy probe wins; no cache or retained roots ship.

Literal-memory copy loop: preserve the indexed destination, advance only the
UTF-16 source, and use a bottom-tested loop under the positive-count guard.
Matching-profile Splay 4.982718 -> 4.972070G (-0.214%); RegExp -0.046%,
TypeScript -0.0048%, startup +0.029%. 8–129-unit ASCII/wide probes improve
0.29–3.12%. Eight whole-module variants pass. No allocation, retention, or
copied-byte change. Native helper 411 -> 444 B; total text/cwasm +4 KiB; raw
runtime -3 B. First advancing-destination prototype regressed wide copies and
was discarded. Receipts: alloc-s6-memory-write-index and alloc-s6-write-*-micro-*.

UTF-16 substring follow-up: seed the width scan with unit zero, skipping the
rest when that unit already proves wide storage is required. 2/8/16/31-unit
wide slices from long backing improve 1.45/6.12/11.69/20.47%; narrowable and
late-wide cases improve 0.27–0.51%. Splay/RegExp/TypeScript flat, startup -0.09%,
page +0.17% scheduling-sensitive. Native text/cwasm unchanged, portable runtime
+14 B. No allocations/copies/retention changed. Six whole-module variants and
eight threshold-2 encode-checked cases pass. Receipts: alloc-s6-leading-wide,
alloc-s6-wide-width-{before,after}.

Array growth follow-up: omit a zero-length array.copy when growing from empty
storage, for both reference and numeric backings. 1/2/4/8-element empty-literal
push probes save about 0.77/0.64/0.44/0.25%; 128 elements flat. Matching-profile
Splay -0.024%, TypeScript -0.009%, RegExp flat. Page +1.0% is scheduling-sensitive.
Native text/cwasm unchanged, raw runtime +16 B; no allocation/capacity change.
82 array-related whole-module variants and 12 encode-checked threshold-2 cases
pass (494 entries / 236 compiled bodies). Receipts: alloc-s6-empty-growth and
alloc-s6-array-micro-{before,after}.

Object-literal cache validation: nest the count guards so small literals stop
after their final key. Every supplied key is still checked, including relocated
unit keys and cache collisions. One/two/three/four-field probes save
1.25/0.91/0.58/0.28%; five/six fields flat. Binarytrees10 0.158342 -> 0.156718G
(-1.026%); Splay -0.195%, TypeScript -0.001%. 34 literal-related whole-module
variants pass. No allocation, retention, copied-byte, ABI, or size change.
Native fs_new_literal remains 3,510 B; only branch destinations change.
Receipts: alloc-s6-literal-guards, alloc-s6-literal-micro-{before,after}.

## Allocation release batch at 0c57ca29

Six changes after merge defc2723: bounded wide-slice sharing, tiny-copy seeding,
advancing literal-copy sources, leading-wide scan skipping, empty-array growth
copy skipping, and nested literal-key count guards. Full ownership/layout audit,
focused allocation/RSS wins, rejected prototypes and limits: [runtime-alloc.md](runtime-alloc.md).

Ready runtimes, warm units; CPUs 20–29; three instruction counts, shared host.
Own baseline/final fast binaries de7bcdc2ecd291c4/d76b8b3775a73593; verified
release a9f72ab2021e4cf5. The main probe changed during the session: frozen final
main 3b5e5455b04111f5, historical main 7093ff1356d68339. Release/main comparisons
include inherited changes. An early benchmark used the prior release before the
queued build completed; all those stale-release results are discarded.

| Workload | Own baseline G | Final fast G | Isolated change | Release G | Frozen main G | Release/main |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| box2d | 1.928881 | 1.928825 | -0.003% | 1.886401 | 1.885384 | +0.054% |
| code-load | 5.804151 | 5.803963 | -0.003% | 5.359068 | 5.326331 | +0.615% |
| crypto | 0.922474 | 0.922362 | -0.012% | 0.918951 | 0.918992 | -0.004% |
| deltablue | 1.459264 | 1.458706 | -0.038% | 1.453743 | 1.454300 | -0.038% |
| earley-boyer | 1.229503 | 1.229503 | -0.000% | 1.138672 | 1.138692 | -0.002% |
| gbemu | 9.171130 | 9.170807 | -0.004% | 9.082447 | 9.083523 | -0.012% |
| mandreel | 57.433206 | 57.433244 | +0.000% | 57.386030 | 57.384305 | +0.003% |
| navier-stokes | 1.979720 | 1.979717 | -0.000% | 1.980043 | 1.980057 | -0.001% |
| pdfjs | 3.907819 | 3.904653 | -0.081% | 3.607402 | 3.612610 | -0.144% |
| raytrace | 1.484271 | 1.484277 | +0.000% | 1.482342 | 1.482155 | +0.013% |
| regexp | 4.393891 | 4.391729 | -0.049% | 4.371466 | 4.395867 | -0.555% |
| richards | 1.200866 | 1.200863 | -0.000% | 1.198199 | 1.198204 | -0.000% |
| splay | 4.983541 | 4.961187 | -0.449% | 4.148683 | 4.213099 | -1.529% |
| typescript | 18.496221 | 18.493587 | -0.014% | 17.579904 | 17.583256 | -0.019% |
| zlib | 133.699358 | 133.703333 | +0.003% | 133.072279 | 133.064738 | +0.006% |
| plb-binarytrees | 0.158346 | 0.156706 | -1.036% | 0.153744 | 0.155394 | -1.062% |
| plb-nbody | 0.413646 | 0.413635 | -0.003% | 0.412661 | 0.412677 | -0.004% |
| plb-spectral-norm | 0.374119 | 0.374103 | -0.004% | 0.372946 | 0.372957 | -0.003% |
| page | 0.448016 | 0.450492 | +0.553% | 0.337488 | 0.340372 | -0.847% |
| startup | 0.026862 | 0.026855 | -0.023% | 0.026151 | 0.026173 | -0.084% |

Isolated aggregate 249.515283 -> 249.488547G (-0.0107%);
release vs frozen main 245.968619/246.029083G (-0.0246%),
vs historical main -7.468%. Page tier scheduling varies; no isolated
page speed win is established. Startup is flat. Runtime Wasm/native text match
fast/release; 20 common unit Wasm files and 38 native unit text sections also match.
Total runtime native text/cwasm grow 4,096 B; raw runtime +94 B from session start.

### Latest top 50 runtime helpers

Sampled self instructions include inlined code; guest share includes program code.
Logical calls come from a separate instrumented run (19/20 workloads; diagnostic
spectral-norm lacks SharedArrayBuffer support). Dynamic unit-local helpers are
lower bounds. Zero entries mean unavailable, not unused. These are estimates,
not exact instruction-per-call measurements.

| Helper | Guest share | Estimated instructions | Entry lower bound | Instructions/entry upper estimate |
| --- | ---: | ---: | ---: | ---: |
| fs_get_numeric_index | 8.65% | 18,851,876,733 | >=114,759,052 | <=164.3 |
| fs_element_int32_index | 8.20% | 17,856,166,039 | >=0 | N/A |
| get_variable | 5.33% | 11,603,318,850 | >=144,864,509 | <=80.1 |
| fs_bit_or | 4.02% | 8,763,025,766 | >=75,327,183 | <=116.3 |
| fs_box_number | 3.19% | 6,950,665,636 | >=302,621,773 | <=23.0 |
| get_property_or_array_value | 3.10% | 6,755,225,107 | >=44,473,728 | <=151.9 |
| fs_typedarray_set_f64_fast | 2.96% | 6,438,342,867 | >=80,619,234 | <=79.9 |
| fs_read_named_property_at | 2.91% | 6,331,174,174 | >=97,411,790 | <=65.0 |
| fs_set_numeric_number | 2.34% | 5,103,820,554 | >=71,374,101 | <=71.5 |
| fs_typedarray_get_f64_fast | 2.05% | 4,455,383,337 | >=45,024,048 | <=99.0 |
| fs_element_split_index | 1.94% | 4,229,210,177 | >=37,331,817 | <=113.3 |
| fs_set_numeric_index | 1.70% | 3,703,799,482 | >=53,018,850 | <=69.9 |
| add | 1.38% | 3,001,942,882 | >=65,260,888 | <=46.0 |
| cast_ref_to_i32_bool | 1.26% | 2,748,742,964 | >=86,450,091 | <=31.8 |
| set_property_value_at | 1.14% | 2,481,419,346 | >=24,326,103 | <=102.0 |
| fs_pair_add_rn_split | 0.93% | 2,019,529,521 | >=44,238,883 | <=45.7 |
| fs_pair_add_ns_split | 0.91% | 1,991,544,061 | >=13,779,647 | <=144.5 |
| fs_read_method_at | 0.74% | 1,607,321,356 | >=16,802,252 | <=95.7 |
| fs_lazy_value | 0.72% | 1,560,419,199 | >=18,910,303 | <=82.5 |
| fs_call_scalar1_split | 0.64% | 1,397,807,954 | >=12,727,247 | <=109.8 |
| fs_is_uint8array | 0.55% | 1,206,624,798 | >=51,112,863 | <=23.6 |
| fs_property_split_at | 0.53% | 1,158,467,766 | >=18,123,508 | <=63.9 |
| fs_bit_shl | 0.53% | 1,147,073,886 | >=14,426,851 | <=79.5 |
| fs_call_scalar0 | 0.48% | 1,042,281,050 | >=7,128,443 | <=146.2 |
| loose_equal | 0.46% | 994,063,268 | >=16,154,312 | <=61.5 |
| fs_string_write | 0.44% | 965,413,697 | >=2,895,473 | <=333.4 |
| set_property_or_array_value | 0.42% | 919,262,470 | >=11,528,951 | <=79.7 |
| fs_pair_add_ln_split | 0.40% | 870,685,196 | >=14,994,211 | <=58.1 |
| fs_pair_local_box | 0.39% | 852,639,516 | >=12,513,458 | <=68.1 |
| fs_read_named_property_miss | 0.39% | 851,805,567 | >=7,087,252 | <=120.2 |
| set_property_value_miss | 0.37% | 811,180,467 | >=6,755,023 | <=120.1 |
| fs_pair_add_rr_split | 0.37% | 807,341,715 | >=14,548,790 | <=55.5 |
| is_null_or_undefined | 0.35% | 772,338,862 | >=58,714,984 | <=13.2 |
| fs_bitwise | 0.35% | 756,001,337 | >=3,786,053 | <=199.7 |
| fs_bit_ushr | 0.29% | 637,076,162 | >=13,325,058 | <=47.8 |
| fs_lazy_box | 0.28% | 601,299,648 | >=17,760,140 | <=33.9 |
| ToNumber | 0.27% | 589,685,240 | >=7,725,038 | <=76.3 |
| fs_call_scalar1 | 0.26% | 568,464,435 | >=5,950,601 | <=95.5 |
| ToNumeric | 0.24% | 532,251,879 | >=12,209,060 | <=43.6 |
| fs_bit_and | 0.23% | 507,676,488 | >=8,577,725 | <=59.2 |
| fs_pair_add_lr_split | 0.21% | 455,481,381 | >=10,044,758 | <=45.3 |
| fs_get_property_value_walk | 0.21% | 452,919,791 | >=1,167,537 | <=387.9 |
| fs_scalar_fallback | 0.18% | 396,156,776 | >=1,071,765 | <=369.6 |
| fs_call_scalar3 | 0.17% | 362,397,964 | >=1,365,859 | <=265.3 |
| propertymap_get | 0.17% | 362,203,564 | >=2,374,032 | <=152.6 |
| less_than | 0.17% | 360,444,800 | >=6,883,679 | <=52.4 |
| fs_pair_add_nr_split | 0.16% | 357,323,078 | >=12,738,732 | <=28.1 |
| ToPrimitive | 0.16% | 352,230,656 | >=7,412,930 | <=47.5 |
| fs_compact_append | 0.16% | 345,044,109 | >=1,998,628 | <=172.6 |
| strict_equal | 0.15% | 324,775,651 | >=4,980,556 | <=65.2 |

### Zoo instruction gate kernels

Same fixed-work drivers as perf-gate.py, three ready-runtime counts on CPUs
20–29, run minus setup. No timed harness in these primary speed measurements.

| Kernel | Frozen main M instructions | Release M | Change |
| --- | ---: | ---: | ---: |
| richards | 1170.747 | 1170.733 | -0.001% |
| raytrace | 1454.113 | 1454.319 | +0.014% |
| navier-stokes | 1901.503 | 1901.502 | -0.000% |
| deltablue | 1426.404 | 1425.858 | -0.038% |
| splay | 2002.136 | 1976.686 | -1.271% |
| crypto | 889.062 | 889.000 | -0.007% |

### Direct QuickJS comparison

Three counts on CPU 28; ready runtimes and cold page units; least RSS and median
faults. These are whole-process results and include inherited improvements.

| Workload | Instructions G F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| base | 0.9334 / 1.6175 | 56.5 / 34.9 | 9,925 / 8,557 |
| typescript | 1.3513 / 2.2924 | 77.8 / 66.2 | 17,151 / 16,593 |
| page | 1.1529 / 1.6570 | 65.1 / 35.0 | 11,345 / 8,606 |

Seven-run wall medians on leased CPU 14: page 153 ms F / 177 ms Q; base
preparation 121/154 ms, TypeScript preparation 192/236 ms. Shared-host timing
does not establish a universal speed lead; the earlier Q page 155 ms remains
relevant. Whole-process RSS/fault gaps remain. Final wall scores and exact
censuses are summarized in the lane handoff. No Test262.

### Final Zoo wall scores

Original suites, ready runtime and one untimed script priming run; three
alternating samples on leased CPU 14, shared host. Main 3b5e5455b04111f5
versus release a9f72ab2021e4cf5. These noisy timings are secondary to the
instruction kernels; no isolated wall-speed claim is made.

| Score | Frozen main | Release | Change |
| --- | ---: | ---: | ---: |
| Richards | 2,009 | 1,966 | -2.14% |
| DeltaBlue | 1,924 | 1,918 | -0.31% |
| Crypto | 3,109 | 3,107 | -0.06% |
| RayTrace | 3,817 | 3,802 | -0.39% |
| EarleyBoyer | 6,278 | 6,208 | -1.12% |
| RegExp | 821 | 802 | -2.31% |
| Splay | 5,777 | 6,658 | +15.25% |
| SplayLatency | 5,756 | 5,732 | -0.42% |
| NavierStokes | 5,507 | 5,539 | +0.58% |
| PdfJS | 7,803 | 7,563 | -3.08% |
| Mandreel | 435 | 458 | +5.29% |
| MandreelLatency | 3,777 | 3,615 | -4.29% |
| Gameboy | 3,632 | 3,769 | +3.77% |
| CodeLoad | 343 | 354 | +3.21% |
| Box2D | 5,632 | 5,632 | +0.00% |
| Typescript | 23,927 | 23,212 | -2.99% |
| zlib | N/A | N/A | Timed suite omitted after prior multi-minute stalls; full fixed-work case passes |

Geometric mean of these 16 score ratios: +0.59%;
this is not a complete Zoo score. Detailed per-sample receipts: s6-zoo-scores.

Final isolated page repeat: nine alternating ready-runtime/warm-unit runs on
leased CPU 14 measure 450.644565 -> 450.576145M instructions (-0.015%). The
earlier full-matrix +0.553% is not established as a causal regression. Source
audit corrects an obsolete growth-layout comment: current arrays have 16-byte
headers and eight-byte allocation alignment; retained four-slot buckets can
use up to 16 bytes beyond exact capacity. No capacity policy was changed.

Second nine-run leased-CPU-14 page repeat: 445.454491 ->
445.443699M instructions (-0.002%); 220.244 ->
220.814M cycles (+0.26%). First-set cycles were +2.78%; no causal
cycle/wall win is claimed on this shared host. Both instruction sets are flat.

Large-payload confirmation, binarytrees input 18: two ready-runtime/warm-unit
counts per own fast binary, CPUs 27/28: 73.574296 -> 72.754292G instructions
(-1.115%). Allocation layout/policy stays unchanged. Receipts:
alloc-s6-binarytrees18-{before,after}.

## Allocation batch 91e2fea4 through 6591da51

Four separate changes: lazy Latin-1 primitives, shared bounded byte backing,
shape-key alignment padding, and permanent-pool interner compaction bypass.
See runtime-alloc.md for allocation/live-byte counts, ownership audit and risks.

Runtime prepared untimed; warm units; three fixed-work instruction counts on
CPUs 20–29. Fast process comparisons stay within one profile; final release/main
includes inherited changes. Sampled guest self instructions below include
inlining effects. Runtime and all 20 common unit Wasm / 38 native text sections
match fast/release byte for byte.

| Workload | Own baseline G | Final fast G | Isolated | Main G | Release G | Release/main |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| box2d | 1.928831 | 1.930066 | +0.064% | 1.885384 | 1.886984 | +0.085% |
| code-load | 5.794262 | 5.795980 | +0.030% | 5.326331 | 5.359543 | +0.624% |
| crypto | 0.922436 | 0.922422 | -0.001% | 0.918992 | 0.918964 | -0.003% |
| deltablue | 1.458711 | 1.458756 | +0.003% | 1.454300 | 1.453763 | -0.037% |
| earley-boyer | 1.229530 | 1.229677 | +0.012% | 1.138692 | 1.138742 | +0.004% |
| gbemu | 9.170364 | 9.167539 | -0.031% | 9.083523 | 9.079095 | -0.049% |
| mandreel | 57.433275 | 57.433534 | +0.000% | 57.384305 | 57.386476 | +0.004% |
| navier-stokes | 1.979724 | 1.979732 | +0.000% | 1.980057 | 1.980048 | -0.000% |
| pdfjs | 3.904671 | 3.873055 | -0.810% | 3.612610 | 3.584805 | -0.770% |
| raytrace | 1.484266 | 1.484256 | -0.001% | 1.482155 | 1.482359 | +0.014% |
| regexp | 4.391743 | 4.391617 | -0.003% | 4.395867 | 4.371362 | -0.557% |
| richards | 1.200865 | 1.200866 | +0.000% | 1.198204 | 1.198196 | -0.001% |
| splay | 4.962396 | 4.937259 | -0.507% | 4.213099 | 4.134099 | -1.875% |
| typescript | 18.493652 | 18.495737 | +0.011% | 17.583256 | 17.580973 | -0.013% |
| zlib | 133.702104 | 133.705702 | +0.003% | 133.064738 | 133.079293 | +0.011% |
| plb-binarytrees | 0.156717 | 0.156753 | +0.023% | 0.155394 | 0.153771 | -1.044% |
| plb-nbody | 0.413640 | 0.413633 | -0.002% | 0.412677 | 0.412651 | -0.006% |
| plb-spectral-norm | 0.374092 | 0.374104 | +0.003% | 0.372957 | 0.372948 | -0.002% |
| page | 0.449856 | 0.450004 | +0.033% | 0.340372 | 0.340034 | -0.099% |
| startup | 0.026869 | 0.026889 | +0.074% | 0.026173 | 0.026191 | +0.069% |

Aggregate isolated 249.478003 -> 249.427581G (-0.020%);
release/main 245.940296/246.029083G (-0.036%).
Runtime native text -8,192 B, cwasm -16,312 B; raw runtime +342 B.
CLI hashes: baseline 8152ae01e5b207e7, final fast 064ef2bf0877f5e4,
release af11ac6c4249d6d2, main 3b5e5455b04111f5.

### Allocation batch: top 50 runtime helpers

Entries are logical lower bounds over 19/20 workloads: spectral-norm diagnostic
lacks SharedArrayBuffer, dynamic-unit-local helpers are not instrumented. Zero
is unavailable, not unused. Self instructions/entry are upper estimates.

| Helper | Guest share | Self instructions | Entries | Instructions/entry |
| --- | ---: | ---: | ---: | ---: |
| fs_get_numeric_index | 10.76% | 23,443,600,112 | >=114,759,049 | <=204.3 |
| get_variable | 5.61% | 12,227,242,645 | >=144,864,509 | <=84.4 |
| fs_typedarray_set_f64_fast | 3.67% | 7,984,146,626 | >=80,619,234 | <=99.0 |
| fs_bit_or | 3.41% | 7,418,044,448 | >=75,327,182 | <=98.5 |
| get_property_or_array_value | 3.30% | 7,198,258,165 | >=44,473,727 | <=161.9 |
| fs_read_named_property_at | 3.22% | 7,011,366,015 | >=97,411,807 | <=72.0 |
| fs_box_number | 2.88% | 6,283,427,054 | >=302,621,687 | <=20.8 |
| fs_element_split_index | 2.23% | 4,851,470,458 | >=37,331,855 | <=130.0 |
| fs_typedarray_get_f64_fast | 1.99% | 4,331,810,548 | >=45,024,048 | <=96.2 |
| fs_set_numeric_number | 1.78% | 3,879,069,299 | >=71,374,093 | <=54.3 |
| add | 1.66% | 3,612,983,401 | >=65,260,888 | <=55.4 |
| fs_set_numeric_index | 1.49% | 3,241,015,170 | >=53,018,869 | <=61.1 |
| cast_ref_to_i32_bool | 1.09% | 2,384,052,494 | >=86,450,101 | <=27.6 |
| set_property_value_at | 1.06% | 2,300,152,733 | >=24,326,109 | <=94.6 |
| fs_pair_add_rn_split | 0.81% | 1,768,624,745 | >=44,238,883 | <=40.0 |
| fs_read_method_at | 0.72% | 1,564,209,382 | >=16,802,255 | <=93.1 |
| set_property_or_array_value | 0.67% | 1,458,601,550 | >=11,528,958 | <=126.5 |
| fs_lazy_value | 0.64% | 1,398,062,652 | >=18,910,301 | <=73.9 |
| fs_property_split_at | 0.60% | 1,309,724,674 | >=18,123,542 | <=72.3 |
| fs_call_scalar1_split | 0.59% | 1,275,717,685 | >=12,727,248 | <=100.2 |
| fs_pair_add_ns_split | 0.54% | 1,176,862,416 | >=13,779,647 | <=85.4 |
| fs_is_uint8array | 0.50% | 1,098,417,766 | >=51,112,863 | <=21.5 |
| fs_pair_add_rr_split | 0.46% | 1,006,718,602 | >=14,548,790 | <=69.2 |
| fs_pair_add_ln_split | 0.45% | 979,593,849 | >=14,994,211 | <=65.3 |
| loose_equal | 0.42% | 915,462,968 | >=16,154,312 | <=56.7 |
| fs_pair_local_box | 0.40% | 880,093,713 | >=12,513,487 | <=70.3 |
| fs_string_write | 0.40% | 877,094,744 | >=2,895,472 | <=302.9 |
| fs_call_scalar0 | 0.40% | 872,930,342 | >=7,128,444 | <=122.5 |
| fs_bit_ushr | 0.39% | 860,272,294 | >=13,325,058 | <=64.6 |
| set_property_value_miss | 0.38% | 827,407,133 | >=6,755,024 | <=122.5 |
| fs_bit_shl | 0.38% | 819,783,426 | >=14,426,851 | <=56.8 |
| fs_read_named_property_miss | 0.36% | 793,043,260 | >=7,087,262 | <=111.9 |
| ToNumber | 0.34% | 742,086,063 | >=7,725,038 | <=96.1 |
| fs_lazy_box | 0.34% | 731,239,647 | >=17,760,137 | <=41.2 |
| is_null_or_undefined | 0.33% | 728,865,892 | >=58,714,990 | <=12.4 |
| fs_bitwise | 0.31% | 667,893,911 | >=3,786,053 | <=176.4 |
| fs_call_scalar1 | 0.30% | 651,373,368 | >=5,950,602 | <=109.5 |
| sub | 0.30% | 649,483,938 | >=5,080,452 | <=127.8 |
| ToNumeric | 0.29% | 641,538,427 | >=12,209,024 | <=52.5 |
| fs_bit_and | 0.22% | 486,653,566 | >=8,577,745 | <=56.7 |
| fs_call_scalar3 | 0.22% | 476,326,333 | >=1,365,859 | <=348.7 |
| fs_call_scalar | 0.20% | 430,539,795 | >=32,320,896 | <=13.3 |
| fs_bit_shr | 0.19% | 420,129,946 | >=4,273,121 | <=98.3 |
| less_than | 0.19% | 416,491,552 | >=6,883,679 | <=60.5 |
| strict_equal | 0.19% | 412,310,393 | >=4,980,556 | <=82.8 |
| fs_get_property_value_walk | 0.18% | 386,141,950 | >=1,167,538 | <=330.7 |
| fs_local_string_method_at | 0.17% | 374,207,911 | >=3,844,858 | <=97.3 |
| fs_compact_append | 0.17% | 373,122,173 | >=1,998,629 | <=186.7 |
| ToPrimitive | 0.17% | 360,227,116 | >=7,412,930 | <=48.6 |
| fs_scalar_fallback | 0.15% | 330,353,417 | >=1,071,766 | <=308.2 |

### Allocation batch: primary Zoo instruction kernels

Equivalent run-minus-setup drivers, three ready-runtime counts, CPUs 20–29.

| Kernel | Main M | Release M | Change |
| --- | ---: | ---: | ---: |
| richards | 1170.745 | 1170.725 | -0.002% |
| raytrace | 1454.104 | 1454.320 | +0.015% |
| navier-stokes | 1901.488 | 1901.505 | +0.001% |
| deltablue | 1426.410 | 1425.851 | -0.039% |
| splay | 2001.211 | 1965.050 | -1.807% |
| crypto | 889.023 | 889.007 | -0.002% |

### Allocation batch: preparation and QuickJS

Three ready-runtime Bowser preparation counts; final own probe versus supplied
main, whole-process instructions (startup/base/TypeScript):
- startup: 0.061045 -> 0.060980G (-0.107%).
- base: 0.933494 -> 0.933381G (-0.012%).
- typescript: 1.351501 -> 1.351305G (-0.014%).

Direct three-run instruction/RSS comparison, CPU 28, ready runtimes and
cold page units; least RSS.

| Workload | Instructions G F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| base | 0.9335 / 1.6175 | 58.4 / 35.0 | 9,925 / 8,559 |
| typescript | 1.3512 / 2.2924 | 80.1 / 66.2 | 17,134 / 16,592 |
| page | 1.1529 / 1.6570 | 65.2 / 35.1 | 11,337 / 8,606 |

Broad RSS gaps remain; allocation-specific wins do not settle fixed residency.
Warm startup RSS is higher in the measured binaries despite lower faults,
smaller live GC data and smaller runtime code; post-main smaps does not localize
the transient peak. Isolated cold-page RSS/private peaks differ by under 2 MiB.
No Test262. Correctness: 474 lib tests, eight JS variants, encode-checked
threshold-2 and inf linked selections all pass. Raw receipts: alloc-s7-* / s7-*.

### Allocation batch: Zoo wall scores

Three alternating original-suite runs after priming, leased CPU 14, shared host.
These medians are volatile: initial and final batches flip Splay -19.65% to
+17.77%, NavierStokes +58.94% to -11.42%, and RayTrace -15.93% to +12.38%.
A separate seven-run RayTrace repeat is -1.56% release/main. The six equivalent
fixed-work instruction kernels above provide the primary speed comparison.
Timed Zlib is omitted after prior stalls; its fixed instruction case passes.

| Score | Main | Release | Change |
| --- | ---: | ---: | ---: |
| Richards | 1687.0 | 1555.0 | -7.82% |
| DeltaBlue | 1964.0 | 1866.0 | -4.99% |
| Crypto | 2896.0 | 3062.0 | +5.73% |
| RayTrace | 2891.0 | 3249.0 | +12.38% |
| EarleyBoyer | 6322.0 | 6165.0 | -2.48% |
| RegExp | 819.0 | 819.0 | +0.00% |
| Splay | 5875.0 | 6919.0 | +17.77% |
| SplayLatency | 5306.0 | 5788.0 | +9.08% |
| NavierStokes | 5410.0 | 4792.0 | -11.42% |
| PdfJS | 4308.0 | 5870.0 | +36.26% |
| Mandreel | 1151.0 | 1162.0 | +0.96% |
| MandreelLatency | 8999.0 | 9114.0 | +1.28% |
| Gameboy | 8473.0 | 6816.0 | -19.56% |
| CodeLoad | 360.0 | 344.0 | -4.44% |
| Box2D | 1887.0 | 3059.0 | +62.11% |
| Typescript | 16093.0 | 17813.0 | +10.69% |

### Allocation batch: final QuickJS wall check

Seven-run medians on leased CPU 15, ready runtimes, cold page units. The shared
host gives different timing from the earlier CPU-14 run; RSS/fault gaps remain.

| Workload | Wall ms F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| prepare print(0) | 47 / 12 | 30.5 / 3.5 | 1,574 / 259 |
| prepare dom-shim.js | 47 / 15 | 30.9 / 3.5 | 1,627 / 295 |
| prepare base.js | 320 / 564 | 58.7 / 34.9 | 9,966 / 8,631 |
| prepare typescript.js | 830 / 903 | 80.7 / 66.2 | 17,158 / 16,665 |
| page (prepare + run) | 303 / 297 | 64.1 / 35.1 | 11,397 / 8,681 |




## Allocation session at 2fbf8bea: final evidence

Two commits: 35c4e0a1 (direct literal backing), ecd6c838 (flat byte writes before
rope dispatch). Scope, layout, exact allocation counts, memory, regressions and
remaining costs: [runtime-alloc.md](runtime-alloc.md). No Test262.

Ready runtimes and warm units, three process counts on CPUs 20–29. The fast
columns compare matching host builds. Release/main includes inherited lane
changes and is not the effect of this two-commit batch.

| Workload | Before fast G | Final fast G | Isolated | Release/main |
| --- | ---: | ---: | ---: | ---: |
| box2d | 1.758594 | 1.758516 | -0.004% | -9.028% |
| code-load | 5.807269 | 5.806889 | -0.007% | +0.836% |
| crypto | 0.911289 | 0.911381 | +0.010% | -1.212% |
| deltablue | 1.307131 | 1.306969 | -0.012% | -10.482% |
| earley-boyer | 1.061492 | 1.061475 | -0.002% | -14.774% |
| gbemu | 7.816887 | 7.814813 | -0.027% | -14.936% |
| mandreel | 44.229411 | 44.229401 | -0.000% | -21.801% |
| navier-stokes | 1.968843 | 1.968842 | -0.000% | -0.548% |
| pdfjs | 3.503633 | 3.489152 | -0.413% | -11.403% |
| raytrace | 1.461757 | 1.461758 | +0.000% | -1.507% |
| regexp | 4.370537 | 4.364998 | -0.127% | -1.167% |
| richards | 0.987158 | 0.987150 | -0.001% | -17.842% |
| splay | 4.968535 | 4.948492 | -0.403% | -1.590% |
| typescript | 17.215664 | 17.215203 | -0.003% | -7.363% |
| zlib | 127.470246 | 127.470808 | +0.000% | -4.664% |
| plb-binarytrees | 0.140984 | 0.140967 | -0.012% | -11.275% |
| plb-nbody | 0.399434 | 0.399431 | -0.001% | -3.462% |
| plb-spectral-norm | 0.366922 | 0.366914 | -0.002% | -1.941% |
| page | 0.450831 | 0.450738 | -0.021% | +2.002% |
| startup | 0.026875 | 0.026870 | -0.017% | -0.137% |

All 20: 226.223493 -> 226.180769G (-0.0189%) isolated; release/main 223.394723/246.029083G (-9.200%).

All six Zoo gate kernels (Richards, DeltaBlue, Crypto, RayTrace, Splay,
NavierStokes) improve versus supplied main. Isolated Splay is -0.403%; the
other five deltas are within 0.013%.
Code-load +0.84% and warm tiered page +2.00% versus main are retained in this
table; equivalent own-profile changes are flat. Cold release/main page peak
RSS 64.6/65.0 MiB, faults 11,324/11,322: no broad memory improvement.
Native runtime text/cwasm unchanged; raw runtime +30 B. Fast/release runtime and
20/38 common Wasm/native unit text artifacts match exactly.

### Current top 50 runtime helpers

Instruction sampling estimates aggregated over all 20 workloads. Independent
entry diagnostic covers 19/20 (spectral-norm diagnostic lacks SharedArrayBuffer;
normal CLI passes), so every call count is a lower bound. Dynamic unit-local
helpers are not fully instrumented. Instructions/call are upper bounds and
inlining affects self attribution. Exact process counts are the primary metric.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 10.13% | 19,604,684,590 | >=0 | N/A |
| fs_get_numeric_index | 5.21% | 10,079,184,360 | >=74,538,968 | <=135.2 |
| fs_bit_or | 3.40% | 6,573,645,197 | >=75,327,181 | <=87.3 |
| fs_box_number | 3.25% | 6,301,384,042 | >=302,621,799 | <=20.8 |
| fs_typedarray_set_f64_fast | 3.19% | 6,167,727,877 | >=80,619,234 | <=76.5 |
| fs_typedarray_get_f64_fast | 2.93% | 5,673,052,340 | >=82,296,176 | <=68.9 |
| fs_set_numeric_index | 2.85% | 5,508,849,326 | >=53,018,870 | <=103.9 |
| fs_set_numeric_number | 2.84% | 5,502,306,331 | >=71,374,122 | <=77.1 |
| get_property_or_array_value | 2.51% | 4,860,748,476 | >=44,473,731 | <=109.3 |
| add | 2.44% | 4,732,952,065 | >=65,260,888 | <=72.5 |
| fs_element_split_index | 2.28% | 4,414,850,653 | >=37,331,858 | <=118.3 |
| fs_pair_add_rn_split | 1.22% | 2,354,262,139 | >=44,238,883 | <=53.2 |
| cast_ref_to_i32_bool | 1.21% | 2,344,645,562 | >=86,450,105 | <=27.1 |
| fs_set_property_add_at | 0.86% | 1,673,121,251 | >=4,835,119 | <=346.0 |
| fs_bit_shl | 0.75% | 1,449,257,725 | >=14,426,851 | <=100.5 |
| fs_read_method_at | 0.69% | 1,333,935,099 | >=16,802,259 | <=79.4 |
| set_property_or_array_value | 0.65% | 1,253,290,106 | >=11,528,954 | <=108.7 |
| fs_string_write | 0.60% | 1,165,762,148 | >=2,895,471 | <=402.6 |
| fs_bit_ushr | 0.59% | 1,146,678,933 | >=13,325,058 | <=86.1 |
| fs_call_scalar0 | 0.52% | 1,011,713,520 | >=7,128,445 | <=141.9 |
| loose_equal | 0.52% | 1,007,761,075 | >=16,154,312 | <=62.4 |
| fs_unit_read_at | 0.49% | 942,762,717 | >=51,903,324 | <=18.2 |
| fs_property_split_at | 0.46% | 890,415,120 | >=14,334,676 | <=62.1 |
| fs_call_scalar3 | 0.38% | 743,284,879 | >=1,365,859 | <=544.2 |
| fs_pair_add_ns_split | 0.37% | 717,840,081 | >=13,779,647 | <=52.1 |
| fs_pair_add_ln_split | 0.35% | 676,607,343 | >=14,994,211 | <=45.1 |
| fs_pair_local_box | 0.32% | 625,679,542 | >=12,513,481 | <=50.0 |
| fs_pair_add_nr_split | 0.31% | 608,776,121 | >=12,738,732 | <=47.8 |
| fs_lazy_value | 0.30% | 589,149,245 | >=18,910,303 | <=31.2 |
| fs_read_named_property_at | 0.30% | 587,012,590 | >=22,751,997 | <=25.8 |
| fs_lazy_box | 0.30% | 578,313,989 | >=17,760,140 | <=32.6 |
| fs_bit_and | 0.28% | 535,035,393 | >=8,577,745 | <=62.4 |
| fs_pair_add_rr_split | 0.25% | 488,400,050 | >=14,548,790 | <=33.6 |
| fs_bitwise | 0.25% | 488,146,014 | >=3,786,053 | <=128.9 |
| fs_read_named_property_miss | 0.24% | 468,549,310 | >=6,627,138 | <=70.7 |
| sub | 0.24% | 464,874,584 | >=5,080,452 | <=91.5 |
| fs_call_scalar | 0.23% | 452,087,425 | >=19,415,939 | <=23.3 |
| fs_call_scalar1 | 0.23% | 450,668,933 | >=5,391,002 | <=83.6 |
| ToNumber | 0.23% | 440,823,476 | >=7,725,038 | <=57.1 |
| fs_pair_add_lr_split | 0.21% | 411,653,234 | >=10,044,758 | <=41.0 |
| ToNumeric | 0.20% | 384,048,578 | >=12,209,099 | <=31.5 |
| fs_pair_less_than_ne_value | 0.18% | 347,785,351 | >=3,797,955 | <=91.6 |
| strict_equal | 0.18% | 343,725,188 | >=4,980,556 | <=69.0 |
| fs_pair_mul_rr_split | 0.18% | 343,611,837 | >=4,150,911 | <=82.8 |
| fs_new_literal | 0.18% | 340,160,698 | >=970,967 | <=350.3 |
| fs_call_scalar2 | 0.17% | 337,381,888 | >=3,267,689 | <=103.2 |
| fs_read_other_shape_at | 0.17% | 336,204,658 | >=7,453,661 | <=45.1 |
| fs_get_property_value_walk | 0.17% | 325,517,907 | >=1,167,538 | <=278.8 |
| fs_is_uint8array | 0.17% | 323,637,385 | >=10,892,778 | <=29.7 |
| ToPrimitive | 0.16% | 313,121,737 | >=7,412,930 | <=42.2 |

### Direct QuickJS instruction and memory comparison

Three counts on CPU 28, ready runtimes, cold page units:

| Workload | Instructions G F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| base | 0.9324 / 1.6175 | 59.6 / 35.0 | 9,944 / 8,559 |
| typescript | 1.3498 / 2.2924 | 81.0 / 66.2 | 17,144 / 16,593 |
| page | 1.1567 / 1.6570 | 63.4 / 35.0 | 11,318 / 8,606 |

RSS/fault gaps remain; no wall lead claimed. Both quiet cores were leased at
two attempts, so no current-session wall or Zoo score measurements were made.
All 20 fixed-work workloads, including Zlib, pass. 474 library tests, 22 JS
variants, eight threshold-2 and eight independent-link inf corpus cases pass.
Detailed receipts: target/runtime-loop-work/{alloc-s8-*,s8-*}.

Dynamic-String-first value dispatch was tested and discarded: Splay +0.47%,
PDF.js +0.19%, RegExp +0.07% process instructions versus the byte-first winner.
Eight focused JS variants passed, but the performance hypothesis was wrong.
No source from that prototype remains; artifacts: alloc-s8-string-guard.
## Call lane: source strictness independence

Source closures reuse AGNOSTIC after a transitive context proof. Known-count
200k-call drivers save 58.0–58.1 instructions across strictness modes; getter
wrappers save 87.0. Context is preserved across nested calls and coercions.
The isolated matrix is flat (+0.0090%); release/main +0.0129% includes inherited
work. Runtime text is unchanged and portable Wasm grows 44 B. Context metadata
is mapped text, indexed only during unit compilation. No memory win is claimed.
Generic forwarding was rejected for observer miss costs. Full measurements,
correctness and limits: [runtime-calls.md](runtime-calls.md).

Final source-only 20-workload release profile, ready runtime and primed units.
Self instructions are sampled estimates. No instrumented entry run was made
this session: calls/instructions-per-call below remain N/A. Tiny driver logical
call counts are exact and reported separately. Runtime-helper shares use all
guest instructions as the denominator.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_get_numeric_index | 8.85% | 19,266,536,649 | N/A | N/A |
| fs_element_int32_index | 7.93% | 17,259,499,596 | N/A | N/A |
| get_variable | 7.31% | 15,921,173,393 | N/A | N/A |
| fs_bit_or | 3.10% | 6,754,769,187 | N/A | N/A |
| fs_read_named_property_at | 3.07% | 6,679,447,721 | N/A | N/A |
| get_property_or_array_value | 2.88% | 6,278,261,823 | N/A | N/A |
| fs_box_number | 2.85% | 6,211,315,500 | N/A | N/A |
| fs_typedarray_set_f64_fast | 2.48% | 5,396,999,361 | N/A | N/A |
| fs_set_numeric_number | 2.29% | 4,987,177,699 | N/A | N/A |
| fs_element_split_index | 2.14% | 4,657,705,652 | N/A | N/A |
| fs_set_numeric_index | 1.70% | 3,698,009,344 | N/A | N/A |
| cast_ref_to_i32_bool | 1.40% | 3,042,074,330 | N/A | N/A |
| fs_typedarray_get_f64_fast | 1.31% | 2,853,512,233 | N/A | N/A |
| add | 1.26% | 2,744,084,176 | N/A | N/A |
| set_property_value_at | 1.00% | 2,177,013,300 | N/A | N/A |
| fs_pair_add_rn_split | 0.84% | 1,826,441,169 | N/A | N/A |
| fs_lazy_value | 0.72% | 1,558,009,346 | N/A | N/A |
| fs_is_uint8array | 0.65% | 1,426,151,562 | N/A | N/A |
| fs_read_method_at | 0.62% | 1,340,191,984 | N/A | N/A |
| fs_pair_add_ln_split | 0.61% | 1,319,316,534 | N/A | N/A |
| fs_pair_add_ns_split | 0.60% | 1,314,868,074 | N/A | N/A |
| fs_bit_shl | 0.53% | 1,161,105,024 | N/A | N/A |
| fs_property_split_at | 0.53% | 1,144,858,253 | N/A | N/A |
| set_property_or_array_value | 0.48% | 1,052,653,056 | N/A | N/A |
| fs_string_write | 0.47% | 1,028,883,165 | N/A | N/A |
| is_null_or_undefined | 0.46% | 1,001,718,776 | N/A | N/A |
| fs_call_scalar0 | 0.46% | 992,220,006 | N/A | N/A |
| fs_call_scalar1_split | 0.43% | 937,002,428 | N/A | N/A |
| set_property_value_miss | 0.43% | 932,330,064 | N/A | N/A |
| loose_equal | 0.40% | 866,301,616 | N/A | N/A |
| fs_pair_local_box | 0.39% | 849,435,606 | N/A | N/A |
| fs_read_named_property_miss | 0.34% | 741,234,762 | N/A | N/A |
| fs_bit_ushr | 0.33% | 713,954,495 | N/A | N/A |
| fs_call_scalar3 | 0.30% | 660,508,230 | N/A | N/A |
| fs_bit_and | 0.30% | 656,596,477 | N/A | N/A |
| ToNumeric | 0.30% | 650,555,583 | N/A | N/A |
| fs_pair_add_rr_split | 0.29% | 624,800,567 | N/A | N/A |
| fs_bitwise | 0.28% | 601,416,212 | N/A | N/A |
| sub | 0.27% | 588,540,549 | N/A | N/A |
| ToNumber | 0.24% | 530,625,388 | N/A | N/A |
| fs_call_scalar1 | 0.23% | 510,659,399 | N/A | N/A |
| fs_lazy_box | 0.23% | 495,545,174 | N/A | N/A |
| fs_get_property_value_walk | 0.22% | 486,063,020 | N/A | N/A |
| is_false | 0.22% | 470,612,860 | N/A | N/A |
| fs_call_scalar | 0.21% | 462,787,617 | N/A | N/A |
| fs_pair_mul_rr_split | 0.17% | 380,157,574 | N/A | N/A |
| fs_string_concat | 0.17% | 376,494,421 | N/A | N/A |
| fs_new_literal | 0.17% | 372,396,753 | N/A | N/A |
| fs_pair_less_than_ee_value | 0.16% | 356,995,367 | N/A | N/A |
| fs_call_scalar2 | 0.16% | 347,134,975 | N/A | N/A |

## Allocation batch at 5f9f8753

Empty substring/JSON results share the existing empty primitive. Array.join
reuses its comma, omits a discarded placeholder, and skips empty result backing.
100k empty JSON parses: -1.257%; empty joins: -19.844%; twelve nonempty join
controls: -1.447 to -3.325%. Held-1k probes remove 1,000 wrappers / 32,000 live B
and 4,000 allocations / 16,000 live B respectively.
All 20 matching-fast workloads: 226.170222 -> 226.174729G (+0.0020%, flat).
Native text / cwasm unchanged; raw runtime +20 B. Runtime and all 20 unit Wasm
files plus 38 native text sections match release. Full measured effects, bounds,
private-memory retarget and rejected experiments: [runtime-alloc.md](runtime-alloc.md).

Fresh release top 50 below: self samples are estimates, entries lower bounds
from 19 workloads; spectral-norm lacks SharedArrayBuffer in the diagnostic host.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 9.60% | 18,587,727,070 | >=0 | N/A |
| fs_get_numeric_index | 4.78% | 9,246,517,486 | >=74,538,968 | <=124.0 |
| fs_box_number | 3.69% | 7,145,339,496 | >=302,621,827 | <=23.6 |
| fs_typedarray_set_f64_fast | 3.22% | 6,233,652,852 | >=80,619,234 | <=77.3 |
| fs_bit_or | 3.11% | 6,018,562,995 | >=75,327,181 | <=79.9 |
| fs_typedarray_get_f64_fast | 2.99% | 5,795,242,695 | >=82,296,176 | <=70.4 |
| get_property_or_array_value | 2.86% | 5,529,345,307 | >=44,473,729 | <=124.3 |
| fs_set_numeric_number | 2.67% | 5,170,657,677 | >=71,374,131 | <=72.4 |
| fs_set_numeric_index | 2.59% | 5,012,218,325 | >=53,018,869 | <=94.5 |
| fs_element_split_index | 2.45% | 4,740,397,812 | >=37,331,860 | <=127.0 |
| add | 1.92% | 3,719,470,961 | >=65,260,888 | <=57.0 |
| cast_ref_to_i32_bool | 1.29% | 2,500,264,732 | >=86,450,107 | <=28.9 |
| fs_pair_add_rn_split | 1.14% | 2,215,825,570 | >=44,238,883 | <=50.1 |
| fs_set_property_add_at | 0.78% | 1,510,606,004 | >=4,835,119 | <=312.4 |
| fs_read_method_at | 0.76% | 1,475,354,324 | >=16,802,259 | <=87.8 |
| fs_pair_add_ns_split | 0.75% | 1,449,031,374 | >=13,779,647 | <=105.2 |
| set_property_or_array_value | 0.69% | 1,327,085,891 | >=11,528,960 | <=115.1 |
| fs_unit_read_at | 0.62% | 1,202,007,484 | >=51,903,317 | <=23.2 |
| fs_string_write | 0.59% | 1,137,288,137 | >=2,895,472 | <=392.8 |
| fs_bit_shl | 0.58% | 1,129,280,691 | >=14,426,851 | <=78.3 |
| fs_property_split_at | 0.53% | 1,022,056,304 | >=14,334,693 | <=71.3 |
| fs_pair_add_ln_split | 0.53% | 1,018,892,546 | >=14,994,211 | <=68.0 |
| fs_call_scalar0 | 0.51% | 989,604,405 | >=7,128,444 | <=138.8 |
| fs_bitwise | 0.44% | 847,789,814 | >=3,786,053 | <=223.9 |
| loose_equal | 0.43% | 834,781,180 | >=16,154,312 | <=51.7 |
| fs_pair_local_box | 0.41% | 791,034,751 | >=12,513,488 | <=63.2 |
| fs_pair_add_rr_split | 0.39% | 756,007,076 | >=14,548,790 | <=52.0 |
| fs_read_named_property_at | 0.36% | 701,354,924 | >=22,751,995 | <=30.8 |
| fs_bit_ushr | 0.35% | 680,725,758 | >=13,325,058 | <=51.1 |
| fs_bit_and | 0.33% | 640,364,712 | >=8,577,745 | <=74.7 |
| fs_lazy_box | 0.33% | 637,347,321 | >=17,760,142 | <=35.9 |
| fs_call_scalar3 | 0.33% | 629,445,962 | >=1,365,859 | <=460.8 |
| fs_read_named_property_miss | 0.32% | 620,462,701 | >=6,627,136 | <=93.6 |
| fs_lazy_value | 0.30% | 574,444,441 | >=18,910,305 | <=30.4 |
| fs_pair_greater_than_or_equal_ee_value | 0.30% | 572,862,354 | >=4,373,946 | <=131.0 |
| ToNumber | 0.29% | 567,985,954 | >=7,725,038 | <=73.5 |
| ToNumeric | 0.25% | 492,144,825 | >=12,209,100 | <=40.3 |
| fs_call_scalar1 | 0.25% | 481,775,585 | >=5,391,001 | <=89.4 |
| is_primitive | 0.24% | 459,393,666 | >=7,915,627 | <=58.0 |
| ToPrimitive | 0.21% | 402,662,345 | >=7,412,930 | <=54.3 |
| fs_get_property_value_walk | 0.20% | 395,844,157 | >=1,167,538 | <=339.0 |
| is_false | 0.20% | 378,761,737 | >=7,413,953 | <=51.1 |
| fs_new_literal | 0.19% | 374,193,657 | >=970,967 | <=385.4 |
| fs_pair_less_than_ne_value | 0.19% | 371,385,922 | >=3,797,953 | <=97.8 |
| strict_equal | 0.19% | 361,879,182 | >=4,980,556 | <=72.7 |
| fs_call_scalar | 0.18% | 354,255,020 | >=19,415,937 | <=18.2 |
| fs_read_other_shape_at | 0.17% | 333,036,688 | >=7,453,661 | <=44.7 |
| fs_pair_less_than_ee_value | 0.17% | 324,463,051 | >=3,512,925 | <=92.4 |
| sub | 0.16% | 313,830,654 | >=5,080,452 | <=61.8 |
| fs_is_uint8array | 0.15% | 294,644,361 | >=10,892,778 | <=27.0 |
