# Runtime performance lane

Isolated session: **264.824 -> 263.258G instructions (-0.592%)** on the runtime-loop profile.
Release vs frozen main: **265.808 -> 261.433G (-1.646%)**; includes the integrator merge and earlier numeric wins.
Native runtime text: **8,572,928 -> 8,564,736 bytes (-8 KiB)**. Runtime Wasm +73 bytes. No resident-memory win established.

| Commit | Change | Isolated matrix effect |
| --- | --- | ---: |
| a4c78037 | reuse immutable Number operands for unchanged int32 coercions | -0.091% |
| 94890b4e | two ordered comparisons instead of separate NaN tests | -0.046% |
| 0b832e14 | direct cast branches for bitwise-or guards | -0.356% |
| 0453a712 | Number less-than before the general relational frame | -0.100% |
| 66f3a90b | skip frozen contract rewrites; one clone + two locals avoided/unit | -0.072% cold page; guest code identical |

## Method and correctness

`scripts/runtime-loop.sh --label NAME --reps 3`: shared slots, untimed runtime/unit priming, fixed kernels on CPUs 20–29; exact process medians compare matching host profiles.
Runtime Wasm/native text, all **20 unit Wasm files and 38 unit native text sections match release byte for byte** and remain identical after 66f3a90b (cache build keys normalized).
Current helper builds 1m22s–2m22s; release build 3m35s on the shared host. Main CLI SHA `7093ff1356d68339`; measured runtime batch `8e3fdb30897f624a`.
The **469-test library suite**, final cleanup regression, focused JS variants and encode-checked threshold-2 corpus pass: 14 variants, 128 entries, 66 compilations.
Independent inf corpus: 14 variants pass; final relational change rechecked in both variants. Three contract/metadata unit tests pass. No Test262.
Reuse requires two Numbers, zero RHS and identical int32 result bits. Signed zero, fractions, NaNs, uint32 overflow, BigInts, wrappers and coercion order pass.
Final compiler-only cleanup release `8fb1d944d02ae119`: native runtime text matches the measured batch; warmed startup +0.030% vs main (five runs).
Runtime paths add no allocations, copies, cache roots or retained capacity. Each reused non-pool result avoids a 24-byte box; existing pool bounds stay 256 + 256.
Guard rewriting clones one bounded helper arm during owned runtime compilation and adds two typed locals; frozen unit contracts are untouched. It declines intervening effects or argument writes and keeps the original fallback.
Sequential DSL guards emitted identical Wasm/native code. Applying cast guards to add added 18 Wasm bytes with identical native text; both trials were discarded.

## Top 50 runtime helpers (final release)

Self instructions/share are sampling estimates. Calls and instructions/call require entry instrumentation and remain N/A.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 8.22% | 19,217,577,887 | N/A | N/A |
| fs_get_numeric_index | 5.74% | 13,421,435,667 | N/A | N/A |
| get_variable | 4.86% | 11,353,674,217 | N/A | N/A |
| fs_typedarray_get_f64_fast | 4.42% | 10,323,815,037 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.81% | 8,899,228,798 | N/A | N/A |
| fs_bit_or | 3.03% | 7,090,861,819 | N/A | N/A |
| cast_ref_to_i32_bool | 2.93% | 6,851,389,795 | N/A | N/A |
| fs_read_named_property_at | 2.73% | 6,390,303,860 | N/A | N/A |
| get_property_or_array_value | 2.66% | 6,219,931,986 | N/A | N/A |
| fs_box_number | 2.52% | 5,882,247,528 | N/A | N/A |
| fs_set_numeric_number | 2.26% | 5,283,581,561 | N/A | N/A |
| fs_call_scalar_split | 2.13% | 4,978,269,678 | N/A | N/A |
| fs_set_numeric_index | 1.98% | 4,639,206,836 | N/A | N/A |
| fs_element_split_index | 1.41% | 3,303,926,612 | N/A | N/A |
| add | 1.38% | 3,233,006,321 | N/A | N/A |
| fs_pair_add_ns_split | 1.14% | 2,661,354,797 | N/A | N/A |
| set_property_value_at | 1.05% | 2,456,909,052 | N/A | N/A |
| fs_pair_add_rn_split | 0.79% | 1,839,389,179 | N/A | N/A |
| fs_lazy_value | 0.70% | 1,646,776,014 | N/A | N/A |
| fs_pair_add_ln_split | 0.64% | 1,504,090,434 | N/A | N/A |
| fs_read_method_at | 0.61% | 1,437,073,232 | N/A | N/A |
| fs_string_write | 0.59% | 1,383,182,956 | N/A | N/A |
| fs_bit_ushr | 0.55% | 1,282,070,139 | N/A | N/A |
| fs_property_split_at | 0.52% | 1,208,709,695 | N/A | N/A |
| fs_is_uint8array | 0.50% | 1,175,187,918 | N/A | N/A |
| set_property_or_array_value | 0.48% | 1,126,649,633 | N/A | N/A |
| is_null_or_undefined | 0.47% | 1,109,306,767 | N/A | N/A |
| fs_call_scalar0 | 0.43% | 996,957,674 | N/A | N/A |
| set_property_value_miss | 0.42% | 992,126,693 | N/A | N/A |
| fs_pair_local_box | 0.40% | 942,980,750 | N/A | N/A |
| loose_equal | 0.38% | 883,501,902 | N/A | N/A |
| fs_bit_shl | 0.37% | 867,476,711 | N/A | N/A |
| fs_pair_add_rr_split | 0.35% | 819,650,233 | N/A | N/A |
| fs_bitwise | 0.34% | 797,962,483 | N/A | N/A |
| fs_read_named_property_miss | 0.31% | 715,899,884 | N/A | N/A |
| fs_call_scalar1 | 0.30% | 709,284,488 | N/A | N/A |
| fs_lazy_box | 0.30% | 706,183,489 | N/A | N/A |
| is_primitive | 0.28% | 648,401,642 | N/A | N/A |
| ToNumeric | 0.26% | 613,709,091 | N/A | N/A |
| ToNumber | 0.24% | 567,276,060 | N/A | N/A |
| fs_call_scalar3 | 0.23% | 527,634,661 | N/A | N/A |
| sub | 0.22% | 512,348,437 | N/A | N/A |
| fs_pair_mul_rr_split | 0.19% | 455,473,051 | N/A | N/A |
| ToPrimitive | 0.19% | 452,788,497 | N/A | N/A |
| fs_bit_and | 0.18% | 429,944,571 | N/A | N/A |
| IsLessThan | 0.18% | 420,978,790 | N/A | N/A |
| fs_bit_shr | 0.18% | 418,959,367 | N/A | N/A |
| fs_call_scalar2 | 0.18% | 414,487,662 | N/A | N/A |
| less_than | 0.17% | 400,051,843 | N/A | N/A |
| strict_equal | 0.17% | 386,564,154 | N/A | N/A |

## Release fixed-work matrix

| Workload | Frozen main G | Final G | Main change | Session change* |
| --- | ---: | ---: | ---: | ---: |
| box2d | 1.9402 | 1.9180 | -1.147% | -0.284% |
| code-load | 5.3267 | 5.3312 | +0.085% | -0.014% |
| crypto | 1.1448 | 1.1304 | -1.261% | -0.014% |
| deltablue | 1.4758 | 1.4656 | -0.693% | +0.000% |
| earley-boyer | 1.1494 | 1.1462 | -0.272% | -0.008% |
| gbemu | 9.6591 | 9.5253 | -1.385% | -0.674% |
| mandreel | 61.0618 | 60.6250 | -0.715% | -0.101% |
| navier-stokes | 2.1365 | 2.1120 | -1.147% | +0.000% |
| pdfjs | 3.7484 | 3.6938 | -1.457% | -0.621% |
| raytrace | 1.5275 | 1.5181 | -0.617% | -0.001% |
| regexp | 4.4433 | 4.4275 | -0.356% | -0.000% |
| richards | 1.2152 | 1.1989 | -1.343% | -0.207% |
| splay | 4.0157 | 4.0083 | -0.183% | -0.000% |
| typescript | 17.6046 | 17.4866 | -0.670% | -0.111% |
| zlib | 148.0178 | 144.5103 | -2.370% | -0.946% |
| plb-binarytrees | 0.1728 | 0.1721 | -0.395% | +0.002% |
| plb-nbody | 0.4191 | 0.4140 | -1.203% | -0.115% |
| plb-spectral-norm | 0.3849 | 0.3809 | -1.040% | -0.000% |
| page | 0.3386 | 0.3427 | +1.201% | -0.053% |
| startup | 0.0261 | 0.0261 | +0.034% | +0.016% |

*Session column compares runtime-loop hosts only. All 15 Zoo scripts (17 scores), PLB inputs 10/10000/100, page and startup. Warm page is bimodal (~338/343M); small cold-page differences also vary between receipts.
Six setup-subtracted instruction gate kernels: -1.598% to +0.260% vs main. Splay is the +0.260% outlier; repeat receipt below.
Splay alternating five-run repeat: -0.117%; full-work Splay remains -0.183%.

## Page, preparation and remaining costs

Final-source cold-unit page instructions: 1.154397 -> 1.150918G (-0.301%); five alternating runs, ready runtime.
Cold-unit startup -0.059%; warm startup +0.034%.
Page RSS (least of seven): 63.73 -> 63.93 MiB; process faults 11,387 -> 11,378.
Sampled private peak: 61.84 -> 61.88 MiB. Unique CLI inodes, 2ms samples; differences are too small to establish a memory win.
Same-input QuickJS-NG page: 1.653671G instructions; final Ferroscript -30.40%. QuickJS least RSS 35.10 MiB; median process faults 8,682 (five runs).
Bowser preparation vs current main probe: base 0.933238 -> 0.933195G (-0.005%); typescript 1.351452 -> 1.349232G (-0.164%). Runtime seeded untimed; three runs.
Probe hashes: main `c22e9c6cad6c4f70`, final `e481c249558104ef`. Small RSS changes remain below the host’s ~3 MiB noise floor.
Non-pool Number boxes still allocate 24 bytes. Next: unsigned-shift operand reuse and the other relational wrappers. Fresh Splay samples: 44.8% host, 1.72G estimated instructions in two mark-compact routines; investigate GC in its own lane. Property/call and indexed helpers remain with their owners.
Supplemental page wall-time head-to-head was cancelled after the quiet-core lease remained occupied; exact same-input instruction and memory comparisons are reported above.
Integrator note requires merging trunk before requesting a land; this session forbids that merge. No merge, push or land request. agents.py check passes.

## Zoo scores (shared host, locked CPU 14)

Three-run medians, original harness. Large timing dispersion was observed; scores are descriptive and do not establish isolated speedups.

| Score | Ferroscript | QuickJS-NG | F/Q |
| --- | ---: | ---: | ---: |
| Richards | 1,698 | 1,047 | 1.62 |
| DeltaBlue | 1,622 | 1,046 | 1.55 |
| Crypto | 2,520 | 1,166 | 2.16 |
| RayTrace | 3,883 | 2,363 | 1.64 |
| EarleyBoyer | 6,587 | 2,730 | 2.41 |
| RegExp | 689 | 372 | 1.85 |
| Splay | 3,806 | 2,371 | 1.61 |
| SplayLatency | 3,892 | 6,042 | 0.64 |
| NavierStokes | 1,619 | 767 | 2.11 |
| PdfJS | 5,553 | 4,353 | 1.28 |
| Mandreel | 652 | 809 | 0.81 |
| MandreelLatency | 4,907 | 4,980 | 0.99 |
| Gameboy | 7,016 | 7,296 | 0.96 |
| CodeLoad | 324 | 17,892 | 0.02 |
| Box2D | 4,780 | 4,711 | 1.01 |
| zlib | 1,739 | 1,871 | 0.93 |
| Typescript | 24,044 | 12,761 | 1.88 |
