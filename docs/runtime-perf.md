# Runtime performance lane

Session 2, runtime-loop profile: **264.824 -> 264.583G instructions (-0.091%)** across the fixed-work matrix.
Fresh baseline includes the integrator merge. Release-vs-main validation follows after the batch; do not compare host profiles.
Previous accepted numeric batch reduced its release matrix 1.06% against frozen main and native runtime text by 32 KiB.

| Change | Isolated matrix | Selected effects |
| --- | ---: | --- |
| Reuse unchanged Number in `x | 0` | -0.091% | Gameboy -0.200%; zlib -0.149% |

## Method and correctness

`scripts/runtime-loop.sh --label NAME --reps 3`: shared build limits, untimed private runtime/unit cache priming, fixed kernels on CPUs 20–29.
Instruction counts are whole-process medians; helper estimates use instruction-period perf-map samples. Host wall time is not a speed metric here.
Runtime-loop and release guest native code were verified byte-identical in the previous batch (20 unit Wasm files, 38 native text sections).
Current receipts: `target/runtime-loop-work/numbers-session2-before/` and `numbers-or-reuse-typed/`. Frozen main CLI hash: `7093ff1356d68339`.
Correctness: six focused JS variants pass (default/unoptimized); three release-path CLI cases pass. Explicit Number-return proof unit test is queued.
No Test262. Number casts are accepted as return proofs; unchecked references and BigInt casts remain rejected.
Reuse applies only to two Numbers, zero RHS and identical int32 result bits. -0, fractions, uint32 overflow and NaN keep the original boxing path.
Primitive Numbers are immutable and contain no references. Wrappers remain independent; fallback retains operand coercion order and BigInt errors.
No new allocations, copies, roots, caches or retained capacity. Each reused non-pool result avoids a 24-byte box; resident-memory benefit is unproven.
Native runtime text stays 8,572,928 bytes for this step. Startup and warm page instructions are flat.

## Top 50 runtime helpers (current candidate)

Share and self instructions are sampling estimates. Calls and instructions/call require separate entry instrumentation and remain N/A.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 9.15% | 21,514,266,056 | N/A | N/A |
| fs_get_numeric_index | 5.86% | 13,776,051,466 | N/A | N/A |
| get_variable | 4.97% | 11,687,967,215 | N/A | N/A |
| fs_typedarray_get_f64_fast | 4.16% | 9,791,059,661 | N/A | N/A |
| fs_bit_or | 3.97% | 9,331,628,941 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.17% | 7,454,551,037 | N/A | N/A |
| fs_read_named_property_at | 2.72% | 6,405,965,990 | N/A | N/A |
| fs_box_number | 2.71% | 6,380,218,915 | N/A | N/A |
| get_property_or_array_value | 2.29% | 5,397,639,213 | N/A | N/A |
| fs_call_scalar_split | 2.21% | 5,194,927,551 | N/A | N/A |
| fs_set_numeric_index | 2.16% | 5,090,579,009 | N/A | N/A |
| fs_set_numeric_number | 2.05% | 4,832,745,777 | N/A | N/A |
| fs_element_split_index | 1.54% | 3,633,188,765 | N/A | N/A |
| add | 1.51% | 3,540,049,340 | N/A | N/A |
| cast_ref_to_i32_bool | 1.30% | 3,047,088,485 | N/A | N/A |
| set_property_value_at | 1.05% | 2,475,420,727 | N/A | N/A |
| fs_pair_add_rn_split | 0.94% | 2,202,599,296 | N/A | N/A |
| fs_lazy_value | 0.83% | 1,955,467,974 | N/A | N/A |
| fs_string_write | 0.63% | 1,484,089,038 | N/A | N/A |
| fs_read_method_at | 0.60% | 1,408,292,614 | N/A | N/A |
| fs_pair_add_ns_split | 0.58% | 1,368,861,531 | N/A | N/A |
| fs_bit_shl | 0.56% | 1,319,890,478 | N/A | N/A |
| fs_bit_ushr | 0.53% | 1,239,127,822 | N/A | N/A |
| set_property_or_array_value | 0.50% | 1,182,196,987 | N/A | N/A |
| fs_pair_add_ln_split | 0.50% | 1,174,490,458 | N/A | N/A |
| fs_property_split_at | 0.48% | 1,124,145,474 | N/A | N/A |
| fs_is_uint8array | 0.43% | 1,002,718,094 | N/A | N/A |
| IsLessThan | 0.41% | 969,406,076 | N/A | N/A |
| set_property_value_miss | 0.40% | 952,357,698 | N/A | N/A |
| fs_pair_local_box | 0.38% | 883,176,628 | N/A | N/A |
| fs_call_scalar0 | 0.34% | 803,931,827 | N/A | N/A |
| fs_lazy_box | 0.31% | 726,116,904 | N/A | N/A |
| fs_read_named_property_miss | 0.30% | 694,423,921 | N/A | N/A |
| loose_equal | 0.28% | 654,732,910 | N/A | N/A |
| ToNumeric | 0.27% | 642,119,493 | N/A | N/A |
| fs_call_scalar1 | 0.27% | 641,844,625 | N/A | N/A |
| fs_bit_and | 0.26% | 610,342,921 | N/A | N/A |
| fs_pair_add_rr_split | 0.25% | 593,749,955 | N/A | N/A |
| is_null_or_undefined | 0.25% | 581,959,954 | N/A | N/A |
| fs_bitwise | 0.24% | 557,301,655 | N/A | N/A |
| ToPrimitive | 0.24% | 555,963,982 | N/A | N/A |
| fs_call_scalar3 | 0.24% | 555,239,874 | N/A | N/A |
| ToNumber | 0.21% | 496,102,666 | N/A | N/A |
| fs_get_property_value_walk | 0.19% | 454,618,180 | N/A | N/A |
| fs_pair_mul_rr_split | 0.19% | 453,957,212 | N/A | N/A |
| is_primitive | 0.19% | 442,427,265 | N/A | N/A |
| fs_call_scalar2 | 0.19% | 441,372,861 | N/A | N/A |
| sub | 0.18% | 432,369,130 | N/A | N/A |
| fs_call_scalar | 0.18% | 426,991,702 | N/A | N/A |
| fs_pair_add_nr_split | 0.16% | 377,549,524 | N/A | N/A |

## Fixed-work matrix (runtime-loop host profile)

| Workload | Session baseline G | Current G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.9332 | 1.9332 | +0.001% |
| code-load | 5.7663 | 5.7661 | -0.002% |
| crypto | 1.1337 | 1.1336 | -0.007% |
| deltablue | 1.4678 | 1.4678 | +0.000% |
| earley-boyer | 1.1547 | 1.1547 | -0.000% |
| gbemu | 9.6184 | 9.5992 | -0.200% |
| mandreel | 60.8725 | 60.8685 | -0.007% |
| navier-stokes | 2.1139 | 2.1139 | +0.000% |
| pdfjs | 3.9152 | 3.9154 | +0.005% |
| raytrace | 1.5205 | 1.5205 | -0.000% |
| regexp | 4.4334 | 4.4334 | +0.000% |
| richards | 1.2032 | 1.2035 | +0.024% |
| splay | 4.0100 | 4.0100 | +0.000% |
| typescript | 17.5940 | 17.5944 | +0.003% |
| zlib | 146.6469 | 146.4279 | -0.149% |
| plb-binarytrees | 0.1730 | 0.1730 | +0.002% |
| plb-nbody | 0.4154 | 0.4154 | +0.001% |
| plb-spectral-norm | 0.3820 | 0.3820 | +0.000% |
| page | 0.4435 | 0.4435 | -0.003% |
| startup | 0.0267 | 0.0267 | -0.012% |

## Remaining costs and next helpers

`fs_bit_or` still materializes Boolean type-test results. Inspect its sequential guards next; Number relational comparisons also repeat NaN tests.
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
