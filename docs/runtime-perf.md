# Runtime performance lane

Numeric helpers: fixed-work matrix **267.636 -> 264.932G instructions (-1.01%)**.
Native runtime text **8,605,696 -> 8,568,832 bytes**. No memory win established.

| Commit | Change | Isolated matrix effect |
| --- | --- | ---: |
| 88579a80 | report exact median process counters, sampled helper estimates separately | smoke passed |
| 3352045d | one IEEE exponent guard for ToInt32 | -0.239% |
| 58b701b1 | pool integer producers before f64 conversion | -0.375% |
| 755d0d45 | exclude out-of-pool IEEE bits before truncation | -0.330% |
| 1039dd43 | cheaper immediate and numeric truthiness | -0.116% |
| 69d6fa57 | saturating pool conversion; avoid AST self-copies | +0.003% |
| this batch | reuse the exponent for the modulo bound | +0.043% |

`scripts/runtime-loop.sh --label NAME --reps 3`: shared build limits, untimed private runtime/unit cache priming,
fixed kernels parallel on CPUs 20–29. Whole-process instructions are 3-run medians; self instructions are samples.
Artifacts: `target/runtime-loop-work/` under the labels in the matrix. Frozen main probe SHA-256 `515e9d592ab6ba65`.
Prior batch verified identical runtime/unit native text for runtime-loop vs release; final verification pending.
No new allocations, copies, permanent roots or capacity; integer matching compacts instructions in place.
Pool stays bounded at 256 computed integers plus 256 literal constants. Wrappers remain independent.
No Test262. 22 runtime JS variants pass default/unoptimized; all 467 active library tests pass.
Encode-checked threshold-2 corpus: 18 variants / 116 entries / 62 compilations; independent inf: 18 variants, zero regressions.
Current correctness and final release/Zoo/page/startup checks will be updated before handoff.

## Top 50 runtime helpers (int32-bounds-final)

Share is of sampled guest instructions. Sampling cannot supply calls or instructions/call: entry instrumentation is outstanding.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 9.06% | 21,349,332,288 | N/A | N/A |
| fs_get_numeric_index | 5.41% | 12,752,502,398 | N/A | N/A |
| get_variable | 5.23% | 12,318,802,777 | N/A | N/A |
| fs_typedarray_get_f64_fast | 4.55% | 10,719,229,941 | N/A | N/A |
| fs_bit_or | 3.50% | 8,241,360,077 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.43% | 8,088,298,298 | N/A | N/A |
| get_property_or_array_value | 3.17% | 7,480,209,193 | N/A | N/A |
| fs_box_number | 3.16% | 7,440,742,058 | N/A | N/A |
| fs_read_named_property_at | 2.62% | 6,167,337,797 | N/A | N/A |
| fs_call_scalar_split | 2.22% | 5,228,381,885 | N/A | N/A |
| fs_set_numeric_number | 2.03% | 4,791,754,276 | N/A | N/A |
| fs_set_numeric_index | 1.71% | 4,022,388,980 | N/A | N/A |
| fs_element_split_index | 1.28% | 3,010,576,174 | N/A | N/A |
| cast_ref_to_i32_bool | 1.08% | 2,555,000,519 | N/A | N/A |
| add | 0.99% | 2,336,663,147 | N/A | N/A |
| fs_lazy_value | 0.98% | 2,309,924,050 | N/A | N/A |
| fs_pair_add_rn_split | 0.96% | 2,255,989,815 | N/A | N/A |
| set_property_or_array_value | 0.85% | 2,013,221,215 | N/A | N/A |
| set_property_value_at | 0.84% | 1,975,983,889 | N/A | N/A |
| is_null_or_undefined | 0.77% | 1,807,418,416 | N/A | N/A |
| fs_pair_add_ns_split | 0.65% | 1,538,465,759 | N/A | N/A |
| fs_read_method_at | 0.65% | 1,526,819,429 | N/A | N/A |
| fs_bit_ushr | 0.61% | 1,438,867,966 | N/A | N/A |
| fs_string_write | 0.57% | 1,332,051,751 | N/A | N/A |
| fs_bit_shl | 0.55% | 1,298,091,185 | N/A | N/A |
| IsLessThan | 0.50% | 1,179,885,359 | N/A | N/A |
| fs_property_split_at | 0.49% | 1,162,462,353 | N/A | N/A |
| set_property_value_miss | 0.49% | 1,145,995,444 | N/A | N/A |
| fs_bitwise | 0.41% | 956,260,877 | N/A | N/A |
| fs_call_scalar0 | 0.38% | 904,242,152 | N/A | N/A |
| loose_equal | 0.38% | 891,129,089 | N/A | N/A |
| fs_pair_add_ln_split | 0.34% | 799,219,025 | N/A | N/A |
| fs_pair_local_box | 0.31% | 734,544,501 | N/A | N/A |
| fs_read_named_property_miss | 0.27% | 647,297,778 | N/A | N/A |
| ToNumeric | 0.26% | 617,871,985 | N/A | N/A |
| fs_is_uint8array | 0.26% | 611,812,585 | N/A | N/A |
| fs_call_scalar1 | 0.25% | 586,857,626 | N/A | N/A |
| fs_pair_add_rr_split | 0.25% | 581,169,065 | N/A | N/A |
| is_primitive | 0.24% | 569,336,583 | N/A | N/A |
| fs_lazy_box | 0.21% | 496,620,924 | N/A | N/A |
| fs_call_scalar3 | 0.19% | 455,839,720 | N/A | N/A |
| fs_bit_and | 0.19% | 448,976,188 | N/A | N/A |
| ToPrimitive | 0.19% | 445,608,625 | N/A | N/A |
| fs_call_scalar2 | 0.19% | 441,564,293 | N/A | N/A |
| fs_call_scalar | 0.18% | 428,646,994 | N/A | N/A |
| propertymap_get | 0.17% | 401,615,402 | N/A | N/A |
| fs_pair_add_nr_split | 0.17% | 396,610,264 | N/A | N/A |
| fs_pair_mul_rr_split | 0.17% | 395,556,511 | N/A | N/A |
| ToNumber | 0.16% | 375,758,434 | N/A | N/A |
| strict_equal | 0.16% | 374,727,121 | N/A | N/A |

## Fixed-work matrix

| Workload | numbers-before G | int32-exponent G | integer-boxes G | bit-range-boxes G | truthiness G | saturating-range G | int32-bounds-final G | Total change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| box2d | 1.9500 | 1.9491 | 1.9484 | 1.9348 | 1.9332 | 1.9332 | 1.9329 | -0.87% |
| code-load | 5.7530 | 5.7637 | 5.7571 | 5.7700 | 5.7570 | 5.7658 | 5.7543 | +0.02% |
| crypto | 1.1479 | 1.1475 | 1.1472 | 1.1336 | 1.1337 | 1.1338 | 1.1338 | -1.23% |
| deltablue | 1.4780 | 1.4780 | 1.4717 | 1.4696 | 1.4678 | 1.4678 | 1.4678 | -0.69% |
| earley-boyer | 1.1577 | 1.1577 | 1.1575 | 1.1573 | 1.1547 | 1.1547 | 1.1547 | -0.26% |
| gbemu | 9.6870 | 9.6785 | 9.6538 | 9.6300 | 9.6180 | 9.6184 | 9.6196 | -0.70% |
| mandreel | 61.2479 | 61.2338 | 61.2183 | 60.9210 | 60.8726 | 60.8725 | 60.8751 | -0.61% |
| navier-stokes | 2.1385 | 2.1385 | 2.1385 | 2.1157 | 2.1139 | 2.1139 | 2.1139 | -1.15% |
| pdfjs | 3.9456 | 3.9386 | 3.9310 | 3.9209 | 3.9152 | 3.9152 | 3.9164 | -0.74% |
| raytrace | 1.5299 | 1.5299 | 1.5298 | 1.5241 | 1.5205 | 1.5205 | 1.5205 | -0.62% |
| regexp | 4.4492 | 4.4491 | 4.4377 | 4.4352 | 4.4334 | 4.4334 | 4.4334 | -0.36% |
| richards | 1.2170 | 1.2141 | 1.2063 | 1.2055 | 1.2032 | 1.2032 | 1.2037 | -1.10% |
| splay | 4.0174 | 4.0174 | 4.0176 | 4.0134 | 4.0100 | 4.0100 | 4.0100 | -0.18% |
| typescript | 17.6925 | 17.6871 | 17.6637 | 17.6483 | 17.5939 | 17.5939 | 17.5949 | -0.55% |
| zlib | 148.7745 | 148.1664 | 147.2718 | 146.7974 | 146.6493 | 146.6418 | 146.7608 | -1.35% |
| plb-binarytrees | 0.1737 | 0.1737 | 0.1737 | 0.1732 | 0.1730 | 0.1730 | 0.1730 | -0.39% |
| plb-nbody | 0.4199 | 0.4199 | 0.4198 | 0.4154 | 0.4154 | 0.4154 | 0.4154 | -1.09% |
| plb-spectral-norm | 0.3861 | 0.3860 | 0.3861 | 0.3820 | 0.3820 | 0.3820 | 0.3820 | -1.04% |
| page | 0.4431 | 0.4387 | 0.4379 | 0.4436 | 0.4377 | 0.4435 | 0.4428 | -0.07% |
| startup | 0.0267 | 0.0267 | 0.0267 | 0.0268 | 0.0267 | 0.0267 | 0.0267 | +0.01% |

15 Zoo scripts produce 17 score rows including latency. PLB inputs: 10/10000/100.
Warm page counters are bimodal (~438/444M), so sub-percent warm-page deltas need cold-page confirmation.
Property/call helpers belong to runtime-props; indexed/typed arrays to runtime-arrays; hinted numeric contracts to hints-v2.
Large boxed results still allocate; scalar operand reuse needs a proved numeric return contract.
