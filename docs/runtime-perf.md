# Runtime performance lane

Numeric helpers: fixed-work matrix **267.636 -> 264.811G instructions (-1.06%)**.
Native runtime text **8,605,696 -> 8,589,312 bytes**. No memory win established.

| Commit | Change | Isolated matrix effect |
| --- | --- | ---: |
| 88579a80 | report exact median process counters, sampled helper estimates separately | smoke passed |
| 3352045d | one IEEE exponent guard for ToInt32 | -0.239% |
| 58b701b1 | pool integer producers before f64 conversion | -0.375% |
| 755d0d45 | exclude out-of-pool IEEE bits before truncation | -0.330% |
| this batch | cheaper immediate and numeric truthiness | -0.116% |

`scripts/runtime-loop.sh --label NAME --reps 3`: shared build limits, untimed private runtime/unit cache priming,
fixed kernels parallel on CPUs 20–29. Whole-process instructions are 3-run medians; self instructions are samples.
Artifacts: `target/runtime-loop-work/` under the labels in the matrix. Frozen main probe SHA-256 `515e9d592ab6ba65`.
Prior batch verified identical runtime/unit native text for runtime-loop vs release; final verification pending.
No new allocations, copies, permanent roots or capacity; integer matching compacts instructions in place.
Pool stays bounded at 256 computed integers plus 256 literal constants. Wrappers remain independent.
No Test262. Boxing, exponent and truthiness whole-module regressions pass default/unoptimized.
Encode-checked threshold-2 corpus: 18 variants / 116 entries / 62 compilations; independent inf: 12 variants, zero regressions.
Current correctness and final release/Zoo/page/startup checks will be updated before handoff.

## Top 50 runtime helpers (truthiness)

Share is of sampled guest instructions. Sampling cannot supply calls or instructions/call: entry instrumentation is outstanding.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 9.33% | 21,947,414,426 | N/A | N/A |
| fs_get_numeric_index | 5.34% | 12,568,880,937 | N/A | N/A |
| fs_typedarray_get_f64_fast | 4.97% | 11,684,885,828 | N/A | N/A |
| get_variable | 4.71% | 11,081,170,536 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.54% | 8,330,621,357 | N/A | N/A |
| fs_box_number | 3.18% | 7,471,185,861 | N/A | N/A |
| get_property_or_array_value | 3.06% | 7,198,096,928 | N/A | N/A |
| fs_bit_or | 2.95% | 6,944,438,238 | N/A | N/A |
| fs_read_named_property_at | 2.78% | 6,540,650,039 | N/A | N/A |
| fs_set_numeric_index | 2.23% | 5,257,890,918 | N/A | N/A |
| fs_call_scalar_split | 2.19% | 5,151,217,234 | N/A | N/A |
| fs_set_numeric_number | 2.12% | 4,988,977,623 | N/A | N/A |
| add | 1.74% | 4,086,379,873 | N/A | N/A |
| fs_element_split_index | 1.56% | 3,667,622,850 | N/A | N/A |
| cast_ref_to_i32_bool | 1.18% | 2,781,296,856 | N/A | N/A |
| set_property_value_at | 1.00% | 2,364,414,775 | N/A | N/A |
| fs_pair_add_rn_split | 0.94% | 2,216,238,730 | N/A | N/A |
| fs_lazy_value | 0.87% | 2,036,528,047 | N/A | N/A |
| fs_property_split_at | 0.59% | 1,377,935,513 | N/A | N/A |
| fs_read_method_at | 0.55% | 1,282,451,927 | N/A | N/A |
| fs_pair_add_ln_split | 0.52% | 1,229,865,709 | N/A | N/A |
| fs_pair_add_ns_split | 0.51% | 1,192,356,929 | N/A | N/A |
| set_property_or_array_value | 0.50% | 1,186,708,243 | N/A | N/A |
| fs_string_write | 0.50% | 1,172,097,043 | N/A | N/A |
| fs_bit_ushr | 0.49% | 1,146,531,231 | N/A | N/A |
| fs_bit_shl | 0.48% | 1,118,982,693 | N/A | N/A |
| loose_equal | 0.45% | 1,069,141,841 | N/A | N/A |
| is_null_or_undefined | 0.45% | 1,068,123,671 | N/A | N/A |
| fs_pair_local_box | 0.42% | 987,732,509 | N/A | N/A |
| fs_call_scalar0 | 0.38% | 882,964,549 | N/A | N/A |
| fs_lazy_box | 0.37% | 880,886,737 | N/A | N/A |
| set_property_value_miss | 0.37% | 875,523,672 | N/A | N/A |
| IsLessThan | 0.35% | 824,355,989 | N/A | N/A |
| fs_bitwise | 0.35% | 820,681,459 | N/A | N/A |
| fs_read_named_property_miss | 0.33% | 775,750,234 | N/A | N/A |
| fs_is_uint8array | 0.29% | 688,893,871 | N/A | N/A |
| fs_pair_add_rr_split | 0.29% | 681,797,355 | N/A | N/A |
| fs_call_scalar1 | 0.28% | 668,468,213 | N/A | N/A |
| ToPrimitive | 0.28% | 661,073,806 | N/A | N/A |
| ToNumeric | 0.27% | 642,482,052 | N/A | N/A |
| ToNumber | 0.27% | 640,836,950 | N/A | N/A |
| fs_bit_and | 0.23% | 533,820,936 | N/A | N/A |
| fs_call_scalar | 0.21% | 494,174,970 | N/A | N/A |
| fs_call_scalar3 | 0.19% | 453,237,140 | N/A | N/A |
| propertymap_get | 0.18% | 428,992,694 | N/A | N/A |
| fs_pair_add_nr_split | 0.18% | 427,478,942 | N/A | N/A |
| fs_get_property_value_walk | 0.18% | 421,077,262 | N/A | N/A |
| sub | 0.18% | 419,427,254 | N/A | N/A |
| fs_call_scalar2 | 0.15% | 345,683,628 | N/A | N/A |
| fs_pair_mul_rr_split | 0.15% | 343,538,001 | N/A | N/A |

## Fixed-work matrix

| Workload | numbers-before G | int32-exponent G | integer-boxes G | bit-range-boxes G | truthiness G | Total change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| box2d | 1.9500 | 1.9491 | 1.9484 | 1.9348 | 1.9332 | -0.86% |
| code-load | 5.7530 | 5.7637 | 5.7571 | 5.7700 | 5.7570 | +0.07% |
| crypto | 1.1479 | 1.1475 | 1.1472 | 1.1336 | 1.1337 | -1.23% |
| deltablue | 1.4780 | 1.4780 | 1.4717 | 1.4696 | 1.4678 | -0.69% |
| earley-boyer | 1.1577 | 1.1577 | 1.1575 | 1.1573 | 1.1547 | -0.26% |
| gbemu | 9.6870 | 9.6785 | 9.6538 | 9.6300 | 9.6180 | -0.71% |
| mandreel | 61.2479 | 61.2338 | 61.2183 | 60.9210 | 60.8726 | -0.61% |
| navier-stokes | 2.1385 | 2.1385 | 2.1385 | 2.1157 | 2.1139 | -1.15% |
| pdfjs | 3.9456 | 3.9386 | 3.9310 | 3.9209 | 3.9152 | -0.77% |
| raytrace | 1.5299 | 1.5299 | 1.5298 | 1.5241 | 1.5205 | -0.62% |
| regexp | 4.4492 | 4.4491 | 4.4377 | 4.4352 | 4.4334 | -0.36% |
| richards | 1.2170 | 1.2141 | 1.2063 | 1.2055 | 1.2032 | -1.14% |
| splay | 4.0174 | 4.0174 | 4.0176 | 4.0134 | 4.0100 | -0.18% |
| typescript | 17.6925 | 17.6871 | 17.6637 | 17.6483 | 17.5939 | -0.56% |
| zlib | 148.7745 | 148.1664 | 147.2718 | 146.7974 | 146.6493 | -1.43% |
| plb-binarytrees | 0.1737 | 0.1737 | 0.1737 | 0.1732 | 0.1730 | -0.39% |
| plb-nbody | 0.4199 | 0.4199 | 0.4198 | 0.4154 | 0.4154 | -1.09% |
| plb-spectral-norm | 0.3861 | 0.3860 | 0.3861 | 0.3820 | 0.3820 | -1.04% |
| page | 0.4431 | 0.4387 | 0.4379 | 0.4436 | 0.4377 | -1.22% |
| startup | 0.0267 | 0.0267 | 0.0267 | 0.0268 | 0.0267 | -0.02% |

15 Zoo scripts produce 17 score rows including latency. PLB inputs: 10/10000/100.
Warm page counters are bimodal (~438/444M), so sub-percent warm-page deltas need cold-page confirmation.
Property/call helpers belong to runtime-props; indexed/typed arrays to runtime-arrays; hinted numeric contracts to hints-v2.
Large boxed results still allocate; scalar operand reuse needs a proved numeric return contract.
