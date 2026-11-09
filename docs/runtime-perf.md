# Runtime performance lane

Numeric ToInt32 exponent guard: fixed-work matrix **267.636 -> 266.995G instructions (-0.24%)**.
Zlib -0.41%; Richards -0.24%. Native runtime text 8,605,696 -> 8,601,600 bytes.
No allocation, copying, cache, root or retained-capacity changes. No memory win claimed.

## Changes

| Commit | Change | Evidence |
| --- | --- | --- |
| 88579a80 | median fixed-work counters in loop reports | synthetic 3-sample median/delta smoke passes |
| this batch | ToInt32 uses one IEEE exponent guard | 12 native guard instructions become 5; same modulo fallback |

## Reproduction and scope

`scripts/runtime-loop.sh --label NAME --reps 3` builds under shared limits, primes each
private runtime/unit cache untimed, then runs fixed-work kernels on CPUs 20–29.
Current scratch: `target/runtime-loop-work/{numbers-before,int32-exponent}/`.
Whole-process counters are medians of three runs; helper self instructions are sampled estimates.
Frozen main CLI: SHA-256 `515e9d592ab6ba65`; baseline includes unrelated changes since it.
Runtime-loop/release native-code equivalence was established in the preceding batch; final release verification pending.
Threshold-2 focused corpus: five cases, both compiler variants pass (10 runs). No Test262.
Whole-module regression is waiting for a shared test slot; final encode checks follow.

## Top 50 runtime helpers (exponent candidate)

Sampling cannot supply calls or instructions/call; N/A is deliberate. Entry instrumentation remains outstanding.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 8.39% | 19,925,431,944 | N/A | N/A |
| fs_get_numeric_index | 5.76% | 13,678,999,514 | N/A | N/A |
| get_variable | 5.21% | 12,380,085,699 | N/A | N/A |
| fs_typedarray_get_f64_fast | 4.33% | 10,279,457,476 | N/A | N/A |
| fs_bit_or | 4.20% | 9,979,919,196 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.36% | 7,979,794,545 | N/A | N/A |
| get_property_or_array_value | 3.21% | 7,609,200,790 | N/A | N/A |
| fs_box_number | 2.95% | 7,005,232,623 | N/A | N/A |
| fs_read_named_property_at | 2.83% | 6,712,213,956 | N/A | N/A |
| fs_set_numeric_number | 2.04% | 4,850,550,127 | N/A | N/A |
| fs_call_scalar_split | 2.03% | 4,808,385,911 | N/A | N/A |
| fs_set_numeric_index | 1.99% | 4,719,490,490 | N/A | N/A |
| fs_element_split_index | 1.35% | 3,215,485,697 | N/A | N/A |
| cast_ref_to_i32_bool | 1.27% | 3,006,766,787 | N/A | N/A |
| add | 1.17% | 2,782,853,823 | N/A | N/A |
| fs_pair_add_rn_split | 1.04% | 2,463,780,962 | N/A | N/A |
| fs_pair_add_ns_split | 0.97% | 2,295,400,352 | N/A | N/A |
| set_property_value_at | 0.89% | 2,118,504,811 | N/A | N/A |
| fs_bit_shl | 0.80% | 1,887,427,475 | N/A | N/A |
| fs_read_method_at | 0.68% | 1,623,296,857 | N/A | N/A |
| fs_lazy_value | 0.66% | 1,567,803,856 | N/A | N/A |
| is_null_or_undefined | 0.53% | 1,261,172,985 | N/A | N/A |
| set_property_or_array_value | 0.53% | 1,248,505,078 | N/A | N/A |
| fs_property_split_at | 0.49% | 1,153,776,759 | N/A | N/A |
| fs_bit_ushr | 0.48% | 1,128,886,079 | N/A | N/A |
| fs_string_write | 0.44% | 1,045,978,922 | N/A | N/A |
| fs_pair_local_box | 0.43% | 1,011,625,493 | N/A | N/A |
| set_property_value_miss | 0.37% | 888,862,242 | N/A | N/A |
| loose_equal | 0.37% | 882,782,810 | N/A | N/A |
| fs_pair_add_ln_split | 0.37% | 870,291,429 | N/A | N/A |
| fs_is_uint8array | 0.36% | 850,376,010 | N/A | N/A |
| ToNumber | 0.33% | 794,975,150 | N/A | N/A |
| fs_read_named_property_miss | 0.33% | 771,877,732 | N/A | N/A |
| ToPrimitive | 0.32% | 767,370,302 | N/A | N/A |
| fs_pair_add_rr_split | 0.32% | 751,480,855 | N/A | N/A |
| fs_call_scalar0 | 0.32% | 748,093,021 | N/A | N/A |
| IsLessThan | 0.30% | 711,180,291 | N/A | N/A |
| fs_call_scalar1 | 0.30% | 706,248,520 | N/A | N/A |
| ToNumeric | 0.28% | 676,264,271 | N/A | N/A |
| fs_bit_and | 0.27% | 647,191,240 | N/A | N/A |
| fs_bitwise | 0.25% | 591,304,655 | N/A | N/A |
| fs_call_scalar3 | 0.24% | 565,856,619 | N/A | N/A |
| fs_lazy_box | 0.22% | 532,544,741 | N/A | N/A |
| fs_set_number_key | 0.22% | 524,677,952 | N/A | N/A |
| fs_pair_add_nr_split | 0.22% | 522,032,276 | N/A | N/A |
| fs_call_scalar | 0.22% | 512,069,633 | N/A | N/A |
| is_false | 0.21% | 497,906,826 | N/A | N/A |
| fs_bit_shr | 0.21% | 488,676,616 | N/A | N/A |
| sub | 0.20% | 476,849,505 | N/A | N/A |
| strict_equal | 0.18% | 437,304,810 | N/A | N/A |

## Fixed-work matrix

| Workload | Before G | Exponent G | Change | Frozen main G |
| --- | ---: | ---: | ---: | ---: |
| box2d | 1.9500 | 1.9491 | -0.04% | 1.9580 |
| code-load | 5.7530 | 5.7637 | +0.19% | 5.3266 |
| crypto | 1.1479 | 1.1475 | -0.03% | 1.1630 |
| deltablue | 1.4780 | 1.4780 | -0.00% | 1.4799 |
| earley-boyer | 1.1577 | 1.1577 | -0.00% | 1.1603 |
| gbemu | 9.6870 | 9.6785 | -0.09% | 9.7697 |
| mandreel | 61.2479 | 61.2338 | -0.02% | 62.9994 |
| navier-stokes | 2.1385 | 2.1385 | -0.00% | 2.1536 |
| pdfjs | 3.9456 | 3.9386 | -0.18% | 3.7883 |
| raytrace | 1.5299 | 1.5299 | -0.00% | 1.5349 |
| regexp | 4.4492 | 4.4491 | -0.00% | 4.4522 |
| richards | 1.2170 | 1.2141 | -0.24% | 1.2198 |
| splay | 4.0174 | 4.0174 | -0.00% | 4.0223 |
| typescript | 17.6925 | 17.6871 | -0.03% | 17.6653 |
| zlib | 148.7745 | 148.1664 | -0.41% | 150.0109 |
| plb-binarytrees | 0.1737 | 0.1737 | -0.00% | 0.1745 |
| plb-nbody | 0.4199 | 0.4199 | +0.00% | 0.4255 |
| plb-spectral-norm | 0.3861 | 0.3860 | -0.00% | 0.3898 |
| page | 0.4431 | 0.4387 | -0.97% | 0.3390 |
| startup | 0.0267 | 0.0267 | -0.02% | 0.0261 |

## Remaining work

Integer-produced boxes still convert i32 to f64 and back before probing the bounded 0..255 pool; next candidate removes that work.
Property/call helpers belong to runtime-props; indexed/typed-array helpers belong to runtime-arrays.
Final release, Zoo scores, cold page instructions/faults/private memory and startup checks pending.
The fixed-work set contains 15 zoo scripts (17 score rows counting latency), three PLB kernels, page and startup.
Large boxed results still allocate; the Number pool remains bounded at 256 computed integers plus 256 literal constants.
