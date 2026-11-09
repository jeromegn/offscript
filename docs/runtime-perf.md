# Runtime performance lane

Two numeric helper changes: fixed-work matrix **267.636 -> 265.995G instructions (-0.61%)**.
Zlib -0.41%; Richards -0.24%. Native runtime text 8,605,696 -> 8,601,600 bytes.
No new allocation, copying, cache, root or retained-capacity costs. No memory win claimed.

## Changes

| Commit | Change | Evidence |
| --- | --- | --- |
| 88579a80 | median fixed-work counters in loop reports | synthetic 3-sample median/delta smoke passes |
| 3352045d | ToInt32 uses one IEEE exponent guard | 12 native guard instructions become 5; same modulo fallback |

| this batch | pool integer-produced boxes before f64 conversion | matrix -0.375%; zlib -0.604%; native text -12 KiB |

## Reproduction and scope

`scripts/runtime-loop.sh --label NAME --reps 3` builds under shared limits, primes each
private runtime/unit cache untimed, then runs fixed-work kernels on CPUs 20–29.
Current scratch: `target/runtime-loop-work/{numbers-before,int32-exponent,integer-boxes}/`.
Whole-process counters are medians of three runs; helper self instructions are sampled estimates.
Frozen main CLI: SHA-256 `515e9d592ab6ba65`; baseline includes unrelated changes since it.
Runtime-loop/release native-code equivalence was established in the preceding batch; final release verification pending.
Encode-checked threshold-2 corpus: eight scripts, both compiler variants pass (16 runs, 108 entries, 58 compilations).
Whole-module boxing regression passes default/unoptimized; exponent regression remains queued. No Test262.

## Top 50 runtime helpers (integer-box candidate)

Sampling cannot supply calls or instructions/call; N/A is deliberate. Entry instrumentation remains outstanding.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 8.18% | 19,358,320,174 | N/A | N/A |
| fs_get_numeric_index | 5.12% | 12,103,728,988 | N/A | N/A |
| get_variable | 4.70% | 11,121,341,135 | N/A | N/A |
| fs_typedarray_get_f64_fast | 4.49% | 10,630,925,933 | N/A | N/A |
| fs_box_number | 3.79% | 8,967,711,423 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.25% | 7,695,181,946 | N/A | N/A |
| get_property_or_array_value | 3.10% | 7,342,899,123 | N/A | N/A |
| fs_bit_or | 3.03% | 7,161,700,847 | N/A | N/A |
| fs_read_named_property_at | 2.78% | 6,570,931,903 | N/A | N/A |
| fs_call_scalar_split | 2.36% | 5,579,272,703 | N/A | N/A |
| fs_set_numeric_index | 2.06% | 4,863,988,618 | N/A | N/A |
| fs_set_numeric_number | 1.81% | 4,292,822,764 | N/A | N/A |
| fs_element_split_index | 1.53% | 3,611,628,628 | N/A | N/A |
| add | 1.51% | 3,563,257,832 | N/A | N/A |
| cast_ref_to_i32_bool | 1.12% | 2,659,416,425 | N/A | N/A |
| fs_pair_add_rn_split | 1.05% | 2,486,847,241 | N/A | N/A |
| set_property_value_at | 0.94% | 2,224,111,282 | N/A | N/A |
| fs_lazy_value | 0.83% | 1,955,912,307 | N/A | N/A |
| is_null_or_undefined | 0.63% | 1,482,376,864 | N/A | N/A |
| fs_property_split_at | 0.62% | 1,470,681,268 | N/A | N/A |
| fs_string_write | 0.61% | 1,447,471,192 | N/A | N/A |
| fs_pair_add_ln_split | 0.61% | 1,443,724,825 | N/A | N/A |
| fs_read_method_at | 0.56% | 1,330,511,956 | N/A | N/A |
| fs_pair_add_ns_split | 0.54% | 1,268,189,264 | N/A | N/A |
| fs_bit_ushr | 0.50% | 1,194,455,156 | N/A | N/A |
| set_property_or_array_value | 0.42% | 995,914,253 | N/A | N/A |
| fs_pair_local_box | 0.37% | 865,815,932 | N/A | N/A |
| IsLessThan | 0.35% | 833,038,623 | N/A | N/A |
| fs_call_scalar0 | 0.35% | 832,032,191 | N/A | N/A |
| set_property_value_miss | 0.34% | 803,821,707 | N/A | N/A |
| fs_bit_shl | 0.32% | 756,232,874 | N/A | N/A |
| fs_pair_add_rr_split | 0.31% | 734,034,646 | N/A | N/A |
| ToNumeric | 0.29% | 696,529,316 | N/A | N/A |
| loose_equal | 0.29% | 692,345,359 | N/A | N/A |
| fs_call_scalar1 | 0.29% | 689,837,449 | N/A | N/A |
| fs_read_named_property_miss | 0.28% | 656,509,914 | N/A | N/A |
| ToNumber | 0.28% | 654,816,120 | N/A | N/A |
| fs_bitwise | 0.27% | 628,933,333 | N/A | N/A |
| fs_bit_and | 0.27% | 628,125,929 | N/A | N/A |
| sub | 0.26% | 603,331,552 | N/A | N/A |
| ToPrimitive | 0.24% | 566,257,072 | N/A | N/A |
| fs_is_uint8array | 0.23% | 534,005,553 | N/A | N/A |
| fs_call_scalar | 0.21% | 496,933,135 | N/A | N/A |
| fs_lazy_box | 0.21% | 486,345,452 | N/A | N/A |
| fs_call_scalar3 | 0.20% | 481,894,777 | N/A | N/A |
| fs_pair_mul_rr_split | 0.18% | 432,114,645 | N/A | N/A |
| fs_pair_add_lr_split | 0.18% | 430,224,075 | N/A | N/A |
| is_primitive | 0.17% | 404,940,945 | N/A | N/A |
| fs_compact_append | 0.15% | 359,016,157 | N/A | N/A |
| is_false | 0.15% | 352,093,261 | N/A | N/A |

## Fixed-work matrix

| Workload | Before G | Exponent G | Integer box G | Total change |
| --- | ---: | ---: | ---: | ---: |
| box2d | 1.9500 | 1.9491 | 1.9484 | -0.08% |
| code-load | 5.7530 | 5.7637 | 5.7571 | +0.07% |
| crypto | 1.1479 | 1.1475 | 1.1472 | -0.06% |
| deltablue | 1.4780 | 1.4780 | 1.4717 | -0.43% |
| earley-boyer | 1.1577 | 1.1577 | 1.1575 | -0.02% |
| gbemu | 9.6870 | 9.6785 | 9.6538 | -0.34% |
| mandreel | 61.2479 | 61.2338 | 61.2183 | -0.05% |
| navier-stokes | 2.1385 | 2.1385 | 2.1385 | +0.00% |
| pdfjs | 3.9456 | 3.9386 | 3.9310 | -0.37% |
| raytrace | 1.5299 | 1.5299 | 1.5298 | -0.01% |
| regexp | 4.4492 | 4.4491 | 4.4377 | -0.26% |
| richards | 1.2170 | 1.2141 | 1.2063 | -0.88% |
| splay | 4.0174 | 4.0174 | 4.0176 | +0.01% |
| typescript | 17.6925 | 17.6871 | 17.6637 | -0.16% |
| zlib | 148.7745 | 148.1664 | 147.2718 | -1.01% |
| plb-binarytrees | 0.1737 | 0.1737 | 0.1737 | +0.00% |
| plb-nbody | 0.4199 | 0.4199 | 0.4198 | -0.04% |
| plb-spectral-norm | 0.3861 | 0.3860 | 0.3861 | +0.00% |
| page | 0.4431 | 0.4387 | 0.4379 | -1.16% |
| startup | 0.0267 | 0.0267 | 0.0267 | +0.01% |

## Remaining work

Generic f64 boxes still perform saturation before excluding negative/large values; next candidate tests IEEE bits first.
Property/call helpers belong to runtime-props; indexed/typed-array helpers belong to runtime-arrays.
Final release, Zoo scores, cold page instructions/faults/private memory and startup checks pending.
The fixed-work set contains 15 zoo scripts (17 score rows counting latency), three PLB kernels, page and startup.
Large boxed results still allocate; the Number pool remains bounded at 256 computed integers plus 256 literal constants.
