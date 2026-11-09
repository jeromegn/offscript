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

## Typed-array and indexed-element batch

Family baseline 381d8098; release CLI `5fce7cd55135952f`, frozen main `7093ff1356d68339`.
Same-host-profile, ready-runtime/ready-unit fixed work: **249.047719→242.929144G (-2.457%)**.
Release matrix vs frozen main: **265.814629→241.109979G (-9.294%)**, including inherited work.

| Commit | Change | Isolated matrix effect |
| --- | --- | ---: |
| ab86f152 | fuse boxed linear typed stores | -0.276% |
| 563bc3c5 | Wasm ToUint8Clamp | -0.085% |
| ed02be25 | fuse linear Int16/Uint16 Number loads/stores | -1.186% |
| 276f2b7d | Object-first boxed stores | -0.068% |
| b7e3b9d7 | Object-first boxed reads | -0.860% |

All 20 fixed-work outputs match. Loop/release native code matches for 9 distributed and 44 private-cache objects.
All 9 distributed native images remain at 10,928,128 text / 15,498,384 cwasm bytes; core Wasm +644 bytes.
No new guest allocations, copies, caches or roots. No resident-memory reduction established.
Dispatch tradeoff: Array read/store micros each +1.06%; aggregate wins concentrate in Mandreel (-6.817%) and zlib (-1.597%).
Library: 467 passed; 22 default/unoptimized JS executions and both 22-case encode-checked corpora pass.
6fb676a8 extends large fixed-view resize/regrow coverage: two module executions and two cases per corpus pass.
Warm print(0), seven reps: release/main minimum 14.88/14.63 MiB, equal medians; faults 1,132/1,128.
Cold page: instructions 1.153881→1.153288G; faults 11,320→11,416; minimum RSS 63.66→64.23 MiB.
Ready-runtime Bowser prep: base 0.933315→0.933428G; TypeScript 1.351108→1.351272G, essentially flat.
[Lane report](runtime-arrays.md) has the full matrix, refreshed top 50 runtime-helper samples, source/fixture caveat,
private memory and preparation measurements, targeted Zoo scores, tradeoffs and next opportunities.

Two timing passes on locked CPU 15: page F 0.179–0.219 s / QuickJS 0.187–0.320 s, with substantial variability.
Default warm Zoo score ranges: Gameboy 6,558–6,718 (Q 3,626–5,963), Mandreel 978–1,079 (Q 707–979),
zlib 2,182 (Q 1,963), NavierStokes 4,927 (Q 1,703). Tiered Gameboy and Mandreel latency still trail QuickJS.
Page RSS stays ~64 MiB versus QuickJS ~35 MiB. The instruction wins do not establish a memory win.
