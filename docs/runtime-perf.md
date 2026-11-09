# Runtime performance lane

Session 2, runtime-loop profile: **264.824 -> 263.520G instructions (-0.492%)** across the fixed-work matrix.
Fresh baseline includes the integrator merge. Release-vs-main validation follows after the batch; do not compare host profiles.
Previous accepted numeric batch reduced its release matrix 1.06% against frozen main and native runtime text by 32 KiB.

| Change | Isolated matrix | Selected effects |
| --- | ---: | --- |
| a4c78037: reuse unchanged Number in `x | 0` | -0.091% | Gameboy -0.200%; zlib -0.149% |
| 94890b4e: ordered Number comparison | -0.046% | Gameboy -0.197%; PDF.js -0.151% |
| Direct cast branches in fs_bit_or | -0.356% | zlib -0.642%; helper code -64 bytes |

## Method and correctness

`scripts/runtime-loop.sh --label NAME --reps 3`: shared build limits, untimed private runtime/unit cache priming, fixed kernels on CPUs 20–29.
Instruction counts are whole-process medians; helper estimates use instruction-period perf-map samples. Host wall time is not a speed metric here.
Runtime-loop and release guest native code were verified byte-identical in the previous batch (20 unit Wasm files, 38 native text sections).
Current receipts: `target/runtime-loop-work/numbers-session2-before/` and `numbers-or-cast-guards/`. Frozen main CLI hash: `7093ff1356d68339`.
Correctness: eight focused JS variants and six comparison variants pass (default/unoptimized). Number-return proof unit test passes; guard-decline test queued.
Encode-checked threshold-2 corpus: 10 variants, 60 entries, 32 compilations, zero failures. No Test262. Number casts are accepted as return proofs; unchecked references and BigInt casts remain rejected.
Reuse applies only to two Numbers, zero RHS and identical int32 result bits. -0, fractions, uint32 overflow and NaN keep the original boxing path.
Primitive Numbers are immutable and contain no references. Wrappers remain independent; fallback retains operand coercion order and BigInt errors.
No new allocations, copies, roots, caches or retained capacity. Each reused non-pool result avoids a 24-byte box; resident-memory benefit is unproven.
Native runtime text stays 8,572,928 bytes. Number_lessThan falls from 29 to 24 static native instructions. Warm startup needs a repeat.

## Top 50 runtime helpers (current candidate)

Share and self instructions are sampling estimates. Calls and instructions/call require separate entry instrumentation and remain N/A.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 9.76% | 22,880,485,299 | N/A | N/A |
| fs_get_numeric_index | 6.07% | 14,229,445,961 | N/A | N/A |
| fs_typedarray_get_f64_fast | 4.54% | 10,656,491,972 | N/A | N/A |
| get_variable | 4.33% | 10,147,313,809 | N/A | N/A |
| fs_typedarray_set_f64_fast | 4.08% | 9,571,386,023 | N/A | N/A |
| fs_bit_or | 3.16% | 7,399,717,401 | N/A | N/A |
| get_property_or_array_value | 3.05% | 7,158,797,902 | N/A | N/A |
| fs_read_named_property_at | 2.81% | 6,593,668,517 | N/A | N/A |
| fs_set_numeric_index | 2.60% | 6,093,997,335 | N/A | N/A |
| fs_box_number | 2.55% | 5,975,222,640 | N/A | N/A |
| fs_set_numeric_number | 2.11% | 4,940,110,679 | N/A | N/A |
| fs_call_scalar_split | 2.00% | 4,700,845,219 | N/A | N/A |
| add | 1.83% | 4,295,520,181 | N/A | N/A |
| fs_element_split_index | 1.49% | 3,493,965,584 | N/A | N/A |
| fs_pair_add_rn_split | 1.13% | 2,659,098,267 | N/A | N/A |
| set_property_value_at | 1.12% | 2,628,430,157 | N/A | N/A |
| cast_ref_to_i32_bool | 1.06% | 2,490,628,628 | N/A | N/A |
| fs_lazy_value | 0.70% | 1,635,440,223 | N/A | N/A |
| fs_bit_ushr | 0.53% | 1,251,740,328 | N/A | N/A |
| fs_read_method_at | 0.53% | 1,250,345,928 | N/A | N/A |
| fs_property_split_at | 0.50% | 1,161,254,199 | N/A | N/A |
| set_property_or_array_value | 0.49% | 1,155,975,223 | N/A | N/A |
| fs_is_uint8array | 0.48% | 1,119,029,826 | N/A | N/A |
| fs_string_write | 0.44% | 1,042,109,477 | N/A | N/A |
| fs_bit_shl | 0.44% | 1,025,872,601 | N/A | N/A |
| loose_equal | 0.43% | 1,008,436,198 | N/A | N/A |
| set_property_value_miss | 0.39% | 911,619,322 | N/A | N/A |
| IsLessThan | 0.39% | 910,015,575 | N/A | N/A |
| fs_pair_add_ns_split | 0.35% | 811,551,432 | N/A | N/A |
| fs_pair_local_box | 0.34% | 786,325,005 | N/A | N/A |
| fs_read_named_property_miss | 0.33% | 768,076,444 | N/A | N/A |
| fs_call_scalar0 | 0.32% | 760,180,868 | N/A | N/A |
| fs_pair_add_ln_split | 0.30% | 701,553,033 | N/A | N/A |
| fs_pair_add_rr_split | 0.30% | 692,159,034 | N/A | N/A |
| ToNumber | 0.28% | 654,145,309 | N/A | N/A |
| fs_call_scalar1 | 0.28% | 653,336,452 | N/A | N/A |
| fs_bit_and | 0.27% | 643,722,707 | N/A | N/A |
| fs_lazy_box | 0.26% | 615,770,769 | N/A | N/A |
| ToPrimitive | 0.24% | 557,162,676 | N/A | N/A |
| is_null_or_undefined | 0.22% | 518,426,046 | N/A | N/A |
| fs_pair_add_lr_split | 0.22% | 510,124,390 | N/A | N/A |
| fs_bitwise | 0.20% | 471,903,198 | N/A | N/A |
| fs_pair_add_nr_split | 0.20% | 471,160,748 | N/A | N/A |
| fs_get_property_value_walk | 0.20% | 466,924,501 | N/A | N/A |
| sub | 0.19% | 448,234,476 | N/A | N/A |
| fs_call_scalar3 | 0.19% | 436,647,078 | N/A | N/A |
| fs_pair_mul_rr_split | 0.17% | 404,166,956 | N/A | N/A |
| is_primitive | 0.17% | 396,297,576 | N/A | N/A |
| fs_compact_append | 0.17% | 389,636,846 | N/A | N/A |
| ToNumeric | 0.15% | 350,188,432 | N/A | N/A |

## Fixed-work matrix (runtime-loop host profile)

| Workload | Session baseline G | Current G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.9332 | 1.9317 | -0.076% |
| code-load | 5.7663 | 5.7658 | -0.007% |
| crypto | 1.1337 | 1.1335 | -0.020% |
| deltablue | 1.4678 | 1.4678 | +0.000% |
| earley-boyer | 1.1547 | 1.1546 | -0.003% |
| gbemu | 9.6184 | 9.5766 | -0.435% |
| mandreel | 60.8725 | 60.8441 | -0.047% |
| navier-stokes | 2.1139 | 2.1139 | +0.000% |
| pdfjs | 3.9152 | 3.9096 | -0.144% |
| raytrace | 1.5205 | 1.5205 | -0.001% |
| regexp | 4.4334 | 4.4334 | +0.000% |
| richards | 1.2032 | 1.2030 | -0.018% |
| splay | 4.0100 | 4.0100 | -0.000% |
| typescript | 17.5940 | 17.5869 | -0.040% |
| zlib | 146.6469 | 145.4285 | -0.831% |
| plb-binarytrees | 0.1730 | 0.1730 | +0.003% |
| plb-nbody | 0.4154 | 0.4153 | -0.023% |
| plb-spectral-norm | 0.3820 | 0.3820 | +0.002% |
| page | 0.4435 | 0.4435 | +0.008% |
| startup | 0.0267 | 0.0267 | +0.010% |

## Remaining costs and next helpers

Sequential DSL guards emitted byte-identical Wasm/native text and were discarded. Direct cast branches save 0.356% of the matrix. Apply the same guarded rewrite to add next; relational wrappers still enter IsLessThan’s large frame.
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
