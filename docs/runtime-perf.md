# Runtime performance lane

Session 2, runtime-loop profile: **264.824 -> 264.461G instructions (-0.137%)** across the fixed-work matrix.
Fresh baseline includes the integrator merge. Release-vs-main validation follows after the batch; do not compare host profiles.
Previous accepted numeric batch reduced its release matrix 1.06% against frozen main and native runtime text by 32 KiB.

| Change | Isolated matrix | Selected effects |
| --- | ---: | --- |
| a4c78037: reuse unchanged Number in `x | 0` | -0.091% | Gameboy -0.200%; zlib -0.149% |
| Ordered Number comparison | -0.046% | Gameboy -0.197%; PDF.js -0.151% |

## Method and correctness

`scripts/runtime-loop.sh --label NAME --reps 3`: shared build limits, untimed private runtime/unit cache priming, fixed kernels on CPUs 20–29.
Instruction counts are whole-process medians; helper estimates use instruction-period perf-map samples. Host wall time is not a speed metric here.
Runtime-loop and release guest native code were verified byte-identical in the previous batch (20 unit Wasm files, 38 native text sections).
Current receipts: `target/runtime-loop-work/numbers-session2-before/` and `numbers-ordered-less/`. Frozen main CLI hash: `7093ff1356d68339`.
Correctness: six focused JS variants pass (default/unoptimized); three release-path CLI cases pass. Explicit Number-return proof unit test passes; comparison variants are queued.
Encode-checked threshold-2 corpus: 10 variants, 60 entries, 32 compilations, zero failures. No Test262. Number casts are accepted as return proofs; unchecked references and BigInt casts remain rejected.
Reuse applies only to two Numbers, zero RHS and identical int32 result bits. -0, fractions, uint32 overflow and NaN keep the original boxing path.
Primitive Numbers are immutable and contain no references. Wrappers remain independent; fallback retains operand coercion order and BigInt errors.
No new allocations, copies, roots, caches or retained capacity. Each reused non-pool result avoids a 24-byte box; resident-memory benefit is unproven.
Native runtime text stays 8,572,928 bytes. Number_lessThan falls from 29 to 24 static native instructions. Warm startup needs a repeat.

## Top 50 runtime helpers (current candidate)

Share and self instructions are sampling estimates. Calls and instructions/call require separate entry instrumentation and remain N/A.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 9.40% | 22,115,357,405 | N/A | N/A |
| fs_get_numeric_index | 6.25% | 14,693,237,777 | N/A | N/A |
| fs_typedarray_get_f64_fast | 4.75% | 11,173,416,223 | N/A | N/A |
| get_variable | 4.61% | 10,836,120,288 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.66% | 8,599,491,306 | N/A | N/A |
| fs_bit_or | 3.39% | 7,965,931,877 | N/A | N/A |
| get_property_or_array_value | 3.06% | 7,187,578,621 | N/A | N/A |
| fs_read_named_property_at | 2.80% | 6,592,859,202 | N/A | N/A |
| fs_box_number | 2.76% | 6,491,762,772 | N/A | N/A |
| fs_set_numeric_index | 2.62% | 6,154,483,493 | N/A | N/A |
| fs_set_numeric_number | 2.33% | 5,478,834,703 | N/A | N/A |
| fs_call_scalar_split | 2.04% | 4,790,168,145 | N/A | N/A |
| add | 1.73% | 4,065,172,974 | N/A | N/A |
| fs_element_split_index | 1.67% | 3,932,619,221 | N/A | N/A |
| cast_ref_to_i32_bool | 1.19% | 2,804,202,158 | N/A | N/A |
| fs_pair_add_rn_split | 1.11% | 2,619,349,840 | N/A | N/A |
| set_property_value_at | 1.00% | 2,357,922,457 | N/A | N/A |
| fs_read_method_at | 0.72% | 1,687,486,294 | N/A | N/A |
| fs_lazy_value | 0.69% | 1,617,283,474 | N/A | N/A |
| fs_bit_ushr | 0.52% | 1,220,702,777 | N/A | N/A |
| fs_property_split_at | 0.51% | 1,196,225,724 | N/A | N/A |
| set_property_or_array_value | 0.48% | 1,125,635,415 | N/A | N/A |
| loose_equal | 0.46% | 1,082,545,816 | N/A | N/A |
| fs_string_write | 0.45% | 1,048,706,756 | N/A | N/A |
| fs_is_uint8array | 0.41% | 969,241,555 | N/A | N/A |
| fs_bit_shl | 0.40% | 952,307,271 | N/A | N/A |
| IsLessThan | 0.40% | 949,090,249 | N/A | N/A |
| ToPrimitive | 0.37% | 864,401,041 | N/A | N/A |
| fs_pair_add_rr_split | 0.37% | 863,098,688 | N/A | N/A |
| fs_pair_add_ln_split | 0.33% | 777,489,923 | N/A | N/A |
| set_property_value_miss | 0.33% | 770,191,285 | N/A | N/A |
| fs_read_named_property_miss | 0.32% | 746,499,933 | N/A | N/A |
| fs_pair_add_ns_split | 0.29% | 674,122,310 | N/A | N/A |
| is_null_or_undefined | 0.28% | 652,850,066 | N/A | N/A |
| fs_call_scalar0 | 0.27% | 644,752,567 | N/A | N/A |
| fs_call_scalar1 | 0.27% | 634,821,012 | N/A | N/A |
| fs_bit_and | 0.26% | 610,856,953 | N/A | N/A |
| fs_pair_add_lr_split | 0.25% | 580,094,603 | N/A | N/A |
| fs_pair_local_box | 0.23% | 541,387,435 | N/A | N/A |
| sub | 0.23% | 529,772,329 | N/A | N/A |
| is_primitive | 0.22% | 513,389,252 | N/A | N/A |
| ToNumber | 0.22% | 507,957,808 | N/A | N/A |
| fs_pair_add_nr_split | 0.21% | 504,912,853 | N/A | N/A |
| ToNumeric | 0.20% | 468,883,552 | N/A | N/A |
| fs_lazy_box | 0.19% | 446,951,572 | N/A | N/A |
| fs_bitwise | 0.19% | 435,442,175 | N/A | N/A |
| fs_get_property_value_walk | 0.18% | 425,446,939 | N/A | N/A |
| strict_equal | 0.17% | 391,825,896 | N/A | N/A |
| fs_pair_add_se_split | 0.16% | 368,877,518 | N/A | N/A |
| fs_call_scalar2 | 0.15% | 349,538,296 | N/A | N/A |

## Fixed-work matrix (runtime-loop host profile)

| Workload | Session baseline G | Current G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.9332 | 1.9317 | -0.076% |
| code-load | 5.7663 | 5.7558 | -0.181% |
| crypto | 1.1337 | 1.1335 | -0.016% |
| deltablue | 1.4678 | 1.4678 | +0.000% |
| earley-boyer | 1.1547 | 1.1546 | -0.003% |
| gbemu | 9.6184 | 9.5803 | -0.396% |
| mandreel | 60.8725 | 60.8533 | -0.032% |
| navier-stokes | 2.1139 | 2.1139 | +0.000% |
| pdfjs | 3.9152 | 3.9095 | -0.146% |
| raytrace | 1.5205 | 1.5205 | -0.001% |
| regexp | 4.4334 | 4.4334 | -0.000% |
| richards | 1.2032 | 1.2028 | -0.030% |
| splay | 4.0100 | 4.0100 | -0.000% |
| typescript | 17.5940 | 17.5865 | -0.042% |
| zlib | 146.6469 | 146.3675 | -0.190% |
| plb-binarytrees | 0.1730 | 0.1730 | +0.000% |
| plb-nbody | 0.4154 | 0.4153 | -0.026% |
| plb-spectral-norm | 0.3820 | 0.3820 | +0.003% |
| page | 0.4435 | 0.4428 | -0.156% |
| startup | 0.0267 | 0.0268 | +0.127% |

## Remaining costs and next helpers

Sequential DSL guards emitted byte-identical Wasm/native text and were discarded. Test br_on_cast guards next; generic relational wrappers still enter IsLessThan’s large frame.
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
