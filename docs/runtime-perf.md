# Runtime performance lane

Numeric helpers: fixed-work matrix **267.636 -> 264.819G instructions (-1.05%)**.
Native runtime text **8,605,696 -> 8,572,928 bytes**. No memory win established.

| Commit | Change | Isolated matrix effect |
| --- | --- | ---: |
| 88579a80 | report exact median process counters, sampled helper estimates separately | smoke passed |
| 3352045d | one IEEE exponent guard for ToInt32 | -0.239% |
| 58b701b1 | pool integer producers before f64 conversion | -0.375% |
| 755d0d45 | exclude out-of-pool IEEE bits before truncation | -0.330% |
| 1039dd43 | cheaper immediate and numeric truthiness | -0.116% |
| 69d6fa57 | saturating pool conversion; avoid AST self-copies | +0.003% |

`scripts/runtime-loop.sh --label NAME --reps 3`: shared build limits, untimed private runtime/unit cache priming,
fixed kernels parallel on CPUs 20–29. Whole-process instructions are 3-run medians; self instructions are samples.
Artifacts: `target/runtime-loop-work/` under the labels in the matrix. Frozen main probe SHA-256 `515e9d592ab6ba65`.
Prior batch verified identical runtime/unit native text for runtime-loop vs release; final verification pending.
No new allocations, copies, permanent roots or capacity; integer matching compacts instructions in place.
Pool stays bounded at 256 computed integers plus 256 literal constants. Wrappers remain independent.
No Test262. Boxing and exponent whole-module regressions pass default/unoptimized.
Encode-checked threshold-2 corpus: 16 variants / 108 entries / 58 compilations; independent inf: 12 variants, zero regressions.
Current correctness and final release/Zoo/page/startup checks will be updated before handoff.

## Top 50 runtime helpers (saturating-range)

Share is of sampled guest instructions. Sampling cannot supply calls or instructions/call: entry instrumentation is outstanding.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 8.67% | 20,424,352,579 | N/A | N/A |
| fs_get_numeric_index | 4.72% | 11,109,501,042 | N/A | N/A |
| get_variable | 4.38% | 10,321,841,629 | N/A | N/A |
| get_property_or_array_value | 4.32% | 10,176,937,553 | N/A | N/A |
| fs_typedarray_get_f64_fast | 3.49% | 8,214,826,388 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.44% | 8,101,924,645 | N/A | N/A |
| fs_box_number | 3.34% | 7,869,433,383 | N/A | N/A |
| fs_bit_or | 3.08% | 7,245,196,477 | N/A | N/A |
| fs_read_named_property_at | 2.83% | 6,662,324,101 | N/A | N/A |
| fs_set_numeric_number | 2.60% | 6,119,296,363 | N/A | N/A |
| fs_set_numeric_index | 2.45% | 5,775,049,257 | N/A | N/A |
| fs_call_scalar_split | 1.89% | 4,454,820,912 | N/A | N/A |
| fs_element_split_index | 1.51% | 3,545,787,591 | N/A | N/A |
| add | 1.41% | 3,311,716,070 | N/A | N/A |
| fs_pair_add_rn_split | 1.15% | 2,708,016,646 | N/A | N/A |
| fs_lazy_value | 1.04% | 2,456,276,277 | N/A | N/A |
| set_property_value_at | 1.01% | 2,384,014,912 | N/A | N/A |
| cast_ref_to_i32_bool | 0.98% | 2,317,473,741 | N/A | N/A |
| fs_pair_add_rr_split | 0.66% | 1,564,679,517 | N/A | N/A |
| fs_bit_ushr | 0.61% | 1,439,935,026 | N/A | N/A |
| fs_read_method_at | 0.60% | 1,409,686,986 | N/A | N/A |
| fs_property_split_at | 0.53% | 1,240,585,034 | N/A | N/A |
| set_property_or_array_value | 0.52% | 1,235,356,455 | N/A | N/A |
| fs_bit_shl | 0.51% | 1,199,960,433 | N/A | N/A |
| fs_pair_add_ln_split | 0.46% | 1,083,518,672 | N/A | N/A |
| loose_equal | 0.45% | 1,063,621,023 | N/A | N/A |
| fs_pair_add_lr_split | 0.44% | 1,045,348,752 | N/A | N/A |
| fs_lazy_box | 0.43% | 1,009,292,547 | N/A | N/A |
| fs_string_write | 0.42% | 1,000,463,527 | N/A | N/A |
| is_null_or_undefined | 0.41% | 973,803,715 | N/A | N/A |
| IsLessThan | 0.39% | 918,284,154 | N/A | N/A |
| fs_call_scalar0 | 0.39% | 909,546,364 | N/A | N/A |
| fs_read_named_property_miss | 0.35% | 818,757,443 | N/A | N/A |
| fs_is_uint8array | 0.34% | 796,630,845 | N/A | N/A |
| fs_pair_add_ns_split | 0.33% | 786,611,077 | N/A | N/A |
| set_property_value_miss | 0.33% | 768,188,863 | N/A | N/A |
| fs_call_scalar1 | 0.32% | 744,885,491 | N/A | N/A |
| fs_pair_local_box | 0.30% | 708,047,133 | N/A | N/A |
| fs_compact_append | 0.27% | 629,830,977 | N/A | N/A |
| fs_call_scalar3 | 0.27% | 626,802,856 | N/A | N/A |
| fs_pair_add_nr_split | 0.26% | 604,137,659 | N/A | N/A |
| ToNumber | 0.24% | 559,057,575 | N/A | N/A |
| fs_bit_and | 0.23% | 546,743,012 | N/A | N/A |
| ToNumeric | 0.23% | 536,070,399 | N/A | N/A |
| ToPrimitive | 0.22% | 519,745,401 | N/A | N/A |
| fs_pair_mul_rr_split | 0.22% | 509,570,391 | N/A | N/A |
| fs_bitwise | 0.21% | 499,259,159 | N/A | N/A |
| is_primitive | 0.21% | 487,714,789 | N/A | N/A |
| strict_equal | 0.19% | 453,733,928 | N/A | N/A |
| sub | 0.19% | 448,333,799 | N/A | N/A |

## Fixed-work matrix

| Workload | numbers-before G | int32-exponent G | integer-boxes G | bit-range-boxes G | truthiness G | saturating-range G | Total change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| box2d | 1.9500 | 1.9491 | 1.9484 | 1.9348 | 1.9332 | 1.9332 | -0.86% |
| code-load | 5.7530 | 5.7637 | 5.7571 | 5.7700 | 5.7570 | 5.7658 | +0.22% |
| crypto | 1.1479 | 1.1475 | 1.1472 | 1.1336 | 1.1337 | 1.1338 | -1.23% |
| deltablue | 1.4780 | 1.4780 | 1.4717 | 1.4696 | 1.4678 | 1.4678 | -0.69% |
| earley-boyer | 1.1577 | 1.1577 | 1.1575 | 1.1573 | 1.1547 | 1.1547 | -0.26% |
| gbemu | 9.6870 | 9.6785 | 9.6538 | 9.6300 | 9.6180 | 9.6184 | -0.71% |
| mandreel | 61.2479 | 61.2338 | 61.2183 | 60.9210 | 60.8726 | 60.8725 | -0.61% |
| navier-stokes | 2.1385 | 2.1385 | 2.1385 | 2.1157 | 2.1139 | 2.1139 | -1.15% |
| pdfjs | 3.9456 | 3.9386 | 3.9310 | 3.9209 | 3.9152 | 3.9152 | -0.77% |
| raytrace | 1.5299 | 1.5299 | 1.5298 | 1.5241 | 1.5205 | 1.5205 | -0.62% |
| regexp | 4.4492 | 4.4491 | 4.4377 | 4.4352 | 4.4334 | 4.4334 | -0.36% |
| richards | 1.2170 | 1.2141 | 1.2063 | 1.2055 | 1.2032 | 1.2032 | -1.14% |
| splay | 4.0174 | 4.0174 | 4.0176 | 4.0134 | 4.0100 | 4.0100 | -0.18% |
| typescript | 17.6925 | 17.6871 | 17.6637 | 17.6483 | 17.5939 | 17.5939 | -0.56% |
| zlib | 148.7745 | 148.1664 | 147.2718 | 146.7974 | 146.6493 | 146.6418 | -1.43% |
| plb-binarytrees | 0.1737 | 0.1737 | 0.1737 | 0.1732 | 0.1730 | 0.1730 | -0.40% |
| plb-nbody | 0.4199 | 0.4199 | 0.4198 | 0.4154 | 0.4154 | 0.4154 | -1.09% |
| plb-spectral-norm | 0.3861 | 0.3860 | 0.3861 | 0.3820 | 0.3820 | 0.3820 | -1.04% |
| page | 0.4431 | 0.4387 | 0.4379 | 0.4436 | 0.4377 | 0.4435 | +0.09% |
| startup | 0.0267 | 0.0267 | 0.0267 | 0.0268 | 0.0267 | 0.0267 | -0.02% |

15 Zoo scripts produce 17 score rows including latency. PLB inputs: 10/10000/100.
Warm page counters are bimodal (~438/444M), so sub-percent warm-page deltas need cold-page confirmation.
Property/call helpers belong to runtime-props; indexed/typed arrays to runtime-arrays; hinted numeric contracts to hints-v2.
Large boxed results still allocate; scalar operand reuse needs a proved numeric return contract.

The modulo-bound reuse experiment (ea9587ca) was reverted: alternating 5-run zlib medians
146.642 -> 146.760G instructions (+0.0805%), despite 4 KiB less native text.
