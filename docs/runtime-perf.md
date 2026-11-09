# Numeric runtime performance

Post-merge fixed-work matrix: **252.528 -> 251.987G instructions (-0.2141%)**.
Same runtime-loop host profile; final release and entry-count matrix remain to be recorded.

| Change | Isolated measurement |
| --- | --- |
| 0ee975f5: entry probe, comparable receipts, queued build-slot wait | exact 200,000 unsigned-shift entries on the known-count driver |
| 01ba57b8: direct Number comparisons in `>`, `<=`, `>=` | matrix -0.0713%; 34–40 instructions saved/comparison |
| e7cb4dfe: unsigned zero-shift operand reuse | matrix -0.0520%; zero-shift driver -7.74% (15 instructions/op); nonzero +3.05% (6/op) |
| 7334c10e: nullable-immediate truthiness guard | matrix -0.0370%; heap values save 2 instructions/branch; undefined costs 6 more |
| Direct cast branches for unsigned Number operands | matrix -0.0540%; zero-shift driver saves another 13 instructions/op; nonzero costs 1 more |

Runtime native text +4 KiB; portable Wasm +176 B. Unchanged unsigned operands avoid one 24-byte box outside the small-number pool; no new roots or retained capacity. Native allocation code confirms 0x18 bytes/Number.
Non-Numbers keep IsLessThan and its coercion order; IEEE comparisons preserve NaN, infinities and signed zero.
Both compiler variants pass runtime relations, unsigned identity and truthiness; six direct CLI regressions also pass. Other checks remain queued. No Test262.

## Method and tools

`scripts/runtime-loop.sh --label NAME --reps 2 --previous target/runtime-loop-work/OLD/results.json` uses ready runtimes and primed units on CPUs 20–29.
`--no-profile` gives exact process counts only. Build `--count-probe --build-only`, then pass `--counts-cli target/runtime-loop/examples/runtime_helper_counts` for separate entry counts.
The entry probe injects bounded i64 globals after normal compilation; counted code is never used for speed/memory measurements or normal native caches.
Runtime entries include dynamic callers; unit-local entries cover the initial unit and are lower bounds. Native self samples include inlining, so instructions/entry are estimates. Probe binaries use immutable snapshots; the startup smoke passes with 4,186 counted names.
Counter checks: 200,000 fs_bit_ushr entries and 200,000 less_than_or_equal entries; the latter makes zero IsLessThan calls.
Frozen main probe SHA: 7093ff1356d68339. Process comparisons across host profiles are rejected; helper comparisons require matching inputs.
Build-slot acquisition took over ten minutes with polling; a queued wait acquired a slot and the baseline build itself took 94 s.

## Starting matrix top 50

Self instructions/share are sampling estimates. Entry counts will be filled from the final matching probe.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 8.42% | 18,803,159,266 | N/A | N/A |
| fs_get_numeric_index | 6.38% | 14,228,712,185 | N/A | N/A |
| get_variable | 5.12% | 11,424,047,300 | N/A | N/A |
| fs_typedarray_get_f64_fast | 4.13% | 9,209,416,476 | N/A | N/A |
| fs_bit_or | 3.24% | 7,238,708,369 | N/A | N/A |
| get_property_or_array_value | 3.22% | 7,180,623,177 | N/A | N/A |
| fs_box_number | 2.89% | 6,460,646,905 | N/A | N/A |
| fs_read_named_property_at | 2.84% | 6,336,601,260 | N/A | N/A |
| fs_set_numeric_index | 2.61% | 5,826,760,062 | N/A | N/A |
| fs_set_numeric_number | 2.50% | 5,569,284,749 | N/A | N/A |
| fs_typedarray_set_f64_fast | 2.27% | 5,073,223,206 | N/A | N/A |
| fs_element_split_index | 1.85% | 4,136,285,210 | N/A | N/A |
| add | 1.61% | 3,596,974,874 | N/A | N/A |
| cast_ref_to_i32_bool | 1.19% | 2,655,345,587 | N/A | N/A |
| set_property_value_at | 0.86% | 1,914,625,728 | N/A | N/A |
| fs_pair_add_rn_split | 0.73% | 1,636,862,136 | N/A | N/A |
| fs_lazy_value | 0.69% | 1,547,622,987 | N/A | N/A |
| fs_read_method_at | 0.69% | 1,547,416,863 | N/A | N/A |
| fs_call_scalar1_split | 0.61% | 1,353,510,090 | N/A | N/A |
| fs_bit_ushr | 0.56% | 1,258,012,719 | N/A | N/A |
| set_property_or_array_value | 0.52% | 1,165,239,135 | N/A | N/A |
| fs_pair_add_ns_split | 0.52% | 1,152,046,545 | N/A | N/A |
| loose_equal | 0.49% | 1,083,162,578 | N/A | N/A |
| fs_string_write | 0.48% | 1,076,745,029 | N/A | N/A |
| set_property_value_miss | 0.47% | 1,044,351,585 | N/A | N/A |
| fs_property_split_at | 0.47% | 1,043,640,413 | N/A | N/A |
| fs_bit_shl | 0.46% | 1,037,758,356 | N/A | N/A |
| fs_is_uint8array | 0.46% | 1,037,412,013 | N/A | N/A |
| fs_pair_add_ln_split | 0.44% | 978,665,406 | N/A | N/A |
| fs_call_scalar1 | 0.43% | 953,123,633 | N/A | N/A |
| fs_call_scalar0 | 0.40% | 900,840,726 | N/A | N/A |
| fs_pair_local_box | 0.36% | 814,340,714 | N/A | N/A |
| fs_read_named_property_miss | 0.36% | 794,706,154 | N/A | N/A |
| ToNumeric | 0.35% | 775,385,190 | N/A | N/A |
| fs_bitwise | 0.31% | 688,335,288 | N/A | N/A |
| is_null_or_undefined | 0.30% | 662,159,653 | N/A | N/A |
| fs_pair_add_rr_split | 0.27% | 600,409,125 | N/A | N/A |
| ToNumber | 0.26% | 581,457,937 | N/A | N/A |
| fs_call_scalar3 | 0.25% | 558,271,096 | N/A | N/A |
| ToPrimitive | 0.25% | 553,770,921 | N/A | N/A |
| fs_pair_add_lr_split | 0.24% | 530,196,876 | N/A | N/A |
| fs_lazy_box | 0.24% | 527,036,312 | N/A | N/A |
| fs_bit_and | 0.23% | 521,631,119 | N/A | N/A |
| is_primitive | 0.23% | 515,652,930 | N/A | N/A |
| fs_pair_mul_rr_split | 0.21% | 463,055,688 | N/A | N/A |
| is_false | 0.21% | 459,011,393 | N/A | N/A |
| less_than | 0.19% | 426,530,886 | N/A | N/A |
| IsLessThan | 0.19% | 422,563,968 | N/A | N/A |
| fs_string_concat | 0.18% | 408,234,261 | N/A | N/A |
| propertymap_get | 0.18% | 400,054,225 | N/A | N/A |

## Fixed-work matrix

| Workload | Start G | Current G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.9223 | 1.9201 | -0.114% |
| code-load | 5.7532 | 5.7526 | -0.010% |
| crypto | 1.1031 | 1.1023 | -0.067% |
| deltablue | 1.4557 | 1.4557 | -0.000% |
| earley-boyer | 1.1518 | 1.1517 | -0.012% |
| gbemu | 9.4082 | 9.3573 | -0.541% |
| mandreel | 58.9473 | 58.9183 | -0.049% |
| navier-stokes | 1.9865 | 1.9865 | -0.000% |
| pdfjs | 3.8400 | 3.8383 | -0.042% |
| raytrace | 1.5014 | 1.4995 | -0.125% |
| regexp | 4.4257 | 4.4264 | +0.016% |
| richards | 1.2007 | 1.2007 | +0.000% |
| splay | 4.0096 | 4.0082 | -0.034% |
| typescript | 17.5587 | 17.5380 | -0.118% |
| zlib | 136.8315 | 136.4019 | -0.314% |
| plb-binarytrees | 0.1730 | 0.1729 | -0.077% |
| plb-nbody | 0.4134 | 0.4134 | +0.000% |
| plb-spectral-norm | 0.3756 | 0.3756 | -0.001% |
| page | 0.4435 | 0.4409 | -0.587% |
| startup | 0.0267 | 0.0267 | +0.026% |

Warm page counts are bimodal; small deltas need cold-page confirmation. Warm startup +0.061%; cold confirmation remains.
Final release proof, page/private memory, preparation, Zoo gate kernels and scores remain for the batch handoff.
Property/call helpers and indexed/typed-array helpers remain with their owning lanes.
Next numeric candidates: direct Number branch in truthiness and boxed pair guards.
