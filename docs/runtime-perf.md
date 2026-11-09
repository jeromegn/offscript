# Runtime performance lane

Session 2, runtime-loop profile: **264.824 -> 263.258G instructions (-0.592%)** across the fixed-work matrix.
Fresh baseline includes the integrator merge. Release-vs-main validation follows after the batch; do not compare host profiles.
Previous accepted numeric batch reduced its release matrix 1.06% against frozen main and native runtime text by 32 KiB.

| Change | Isolated matrix | Selected effects |
| --- | ---: | --- |
| a4c78037: reuse unchanged Number in `x | 0` | -0.091% | Gameboy -0.200%; zlib -0.149% |
| 94890b4e: ordered Number comparison | -0.046% | Gameboy -0.197%; PDF.js -0.151% |
| 0b832e14: direct cast branches in fs_bit_or | -0.356% | zlib -0.642%; helper code -64 bytes |
| Direct Number less-than wrapper | -0.100% | Avoid IsLessThan frame for two Numbers |
| Skip frozen numeric contract bodies | avoids one arm clone and two typed-local entries per compiled unit; no guest-code change | |

## Method and correctness

`scripts/runtime-loop.sh --label NAME --reps 3`: shared build limits, untimed private runtime/unit cache priming, fixed kernels on CPUs 20–29.
Instruction counts are whole-process medians; helper estimates use instruction-period perf-map samples. Host wall time is not a speed metric here.
Runtime-loop and release guest native code were verified byte-identical in the previous batch (20 unit Wasm files, 38 native text sections).
Current receipts: `target/runtime-loop-work/numbers-session2-before/` and `numbers-direct-less/`. Frozen main CLI hash: `7093ff1356d68339`.
Correctness: eight focused JS variants and six comparison variants pass (default/unoptimized). Number-return proof unit test passes; guard-decline test passes. All 469 non-ignored library tests pass.
Encode-checked threshold-2 corpus: 14 variants, 128 entries, 66 compilations, zero failures. No Test262. Number casts are accepted as return proofs; unchecked references and BigInt casts remain rejected.
Reuse applies only to two Numbers, zero RHS and identical int32 result bits. -0, fractions, uint32 overflow and NaN keep the original boxing path.
Primitive Numbers are immutable and contain no references. Wrappers remain independent; fallback retains operand coercion order and BigInt errors.
No new allocations, copies, roots, caches or retained capacity. Each reused non-pool result avoids a 24-byte box; resident-memory benefit is unproven.
Native runtime text is 8,564,736 bytes, 8 KiB below the session baseline. Number_lessThan falls from 29 to 24 static native instructions. Warm startup needs a repeat.

## Top 50 runtime helpers (current candidate)

Share and self instructions are sampling estimates. Calls and instructions/call require separate entry instrumentation and remain N/A.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 9.25% | 21,638,569,941 | N/A | N/A |
| fs_get_numeric_index | 5.52% | 12,922,974,657 | N/A | N/A |
| get_variable | 4.36% | 10,191,807,846 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.78% | 8,854,381,331 | N/A | N/A |
| fs_typedarray_get_f64_fast | 3.73% | 8,735,996,518 | N/A | N/A |
| fs_bit_or | 3.56% | 8,338,924,718 | N/A | N/A |
| get_property_or_array_value | 2.98% | 6,982,361,338 | N/A | N/A |
| fs_read_named_property_at | 2.92% | 6,828,958,399 | N/A | N/A |
| fs_box_number | 2.78% | 6,495,190,321 | N/A | N/A |
| fs_set_numeric_index | 2.44% | 5,718,316,601 | N/A | N/A |
| fs_set_numeric_number | 2.28% | 5,333,660,721 | N/A | N/A |
| fs_call_scalar_split | 1.84% | 4,312,299,949 | N/A | N/A |
| add | 1.80% | 4,213,957,729 | N/A | N/A |
| fs_element_split_index | 1.54% | 3,613,708,007 | N/A | N/A |
| fs_pair_add_rn_split | 1.17% | 2,739,882,269 | N/A | N/A |
| fs_lazy_value | 1.14% | 2,673,421,111 | N/A | N/A |
| cast_ref_to_i32_bool | 1.01% | 2,366,203,884 | N/A | N/A |
| set_property_value_at | 0.87% | 2,045,890,394 | N/A | N/A |
| fs_read_method_at | 0.68% | 1,586,529,381 | N/A | N/A |
| fs_bit_shl | 0.58% | 1,350,016,306 | N/A | N/A |
| fs_string_write | 0.57% | 1,325,018,567 | N/A | N/A |
| fs_property_split_at | 0.56% | 1,312,329,771 | N/A | N/A |
| set_property_or_array_value | 0.53% | 1,240,888,402 | N/A | N/A |
| fs_bit_ushr | 0.48% | 1,130,442,475 | N/A | N/A |
| fs_call_scalar0 | 0.47% | 1,099,468,465 | N/A | N/A |
| fs_lazy_box | 0.46% | 1,073,034,344 | N/A | N/A |
| fs_is_uint8array | 0.43% | 1,011,460,881 | N/A | N/A |
| fs_pair_add_ln_split | 0.42% | 974,415,177 | N/A | N/A |
| set_property_value_miss | 0.41% | 958,279,787 | N/A | N/A |
| fs_pair_add_lr_split | 0.37% | 867,886,932 | N/A | N/A |
| fs_pair_add_rr_split | 0.37% | 856,124,977 | N/A | N/A |
| fs_read_named_property_miss | 0.35% | 811,413,395 | N/A | N/A |
| fs_call_scalar1 | 0.34% | 797,455,988 | N/A | N/A |
| loose_equal | 0.34% | 793,349,248 | N/A | N/A |
| fs_pair_local_box | 0.32% | 750,576,868 | N/A | N/A |
| fs_pair_add_ns_split | 0.30% | 697,724,191 | N/A | N/A |
| fs_call_scalar3 | 0.25% | 590,545,737 | N/A | N/A |
| ToPrimitive | 0.24% | 569,171,479 | N/A | N/A |
| ToNumber | 0.23% | 534,651,867 | N/A | N/A |
| IsLessThan | 0.23% | 533,640,521 | N/A | N/A |
| fs_bitwise | 0.22% | 524,980,771 | N/A | N/A |
| sub | 0.22% | 521,325,863 | N/A | N/A |
| fs_bit_and | 0.22% | 515,720,811 | N/A | N/A |
| is_null_or_undefined | 0.21% | 502,525,322 | N/A | N/A |
| fs_pair_add_nr_split | 0.21% | 491,801,249 | N/A | N/A |
| ToNumeric | 0.19% | 455,190,049 | N/A | N/A |
| is_false | 0.19% | 444,095,347 | N/A | N/A |
| is_primitive | 0.19% | 442,206,704 | N/A | N/A |
| fs_pair_add_se_split | 0.19% | 435,143,523 | N/A | N/A |
| fs_call_scalar | 0.18% | 422,722,537 | N/A | N/A |

## Fixed-work matrix (runtime-loop host profile)

| Workload | Session baseline G | Current G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.9332 | 1.9277 | -0.284% |
| code-load | 5.7663 | 5.7655 | -0.014% |
| crypto | 1.1337 | 1.1335 | -0.014% |
| deltablue | 1.4678 | 1.4678 | +0.000% |
| earley-boyer | 1.1547 | 1.1546 | -0.008% |
| gbemu | 9.6184 | 9.5536 | -0.674% |
| mandreel | 60.8725 | 60.8110 | -0.101% |
| navier-stokes | 2.1139 | 2.1139 | +0.000% |
| pdfjs | 3.9152 | 3.8909 | -0.621% |
| raytrace | 1.5205 | 1.5205 | -0.001% |
| regexp | 4.4334 | 4.4334 | -0.000% |
| richards | 1.2032 | 1.2007 | -0.207% |
| splay | 4.0100 | 4.0100 | -0.000% |
| typescript | 17.5940 | 17.5744 | -0.111% |
| zlib | 146.6469 | 145.2602 | -0.946% |
| plb-binarytrees | 0.1730 | 0.1730 | +0.002% |
| plb-nbody | 0.4154 | 0.4149 | -0.115% |
| plb-spectral-norm | 0.3820 | 0.3820 | -0.000% |
| page | 0.4435 | 0.4433 | -0.053% |
| startup | 0.0267 | 0.0267 | +0.016% |

## Remaining costs and next helpers

Sequential DSL guards emitted byte-identical Wasm/native text and were discarded. Direct cast branches save 0.356% of the matrix. The add trial emitted identical native text and 18 extra Wasm bytes, so was discarded. Other relational wrappers still enter IsLessThan’s large frame.
Integrator note requires merging trunk before a land request; this session forbids that merge, so no merge or land request is made.
Property/call and indexed helpers remain with their owners. Splay host samples previously put 1.71G instructions in two mark-compact routines.
Existing bounds stay 256 computed integers plus 256 literal boxes. Source-cold preparation and resident memory require final release checks.

## Zoo scores (previous accepted release; current scores pending)

Three-run medians on locked CPU 14, shared host. These are prior head-to-head scores, not effects of this session.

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
