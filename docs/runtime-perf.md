# Numeric runtime performance

Current session starts at b5210120, after resolving the requested trunk merge.
Shared host; all instruction counts use ready runtimes and primed units on CPUs 20–29.
Runtime-loop and release process counts are never compared directly.

## Current batch

| Step | Isolated evidence |
| --- | --- |
| 414b4052 | Added addition and wide ToInt32 fixed-work drivers and regressions |
| ToInt32 significand extraction | 7–8 instructions saved/large conversion; common driver flat |
| Current matrix | 251.700268 -> 251.619602G (-0.0320%) |
| Native runtime text | 8,581,120 -> 8,568,832 B |
| Helper code | fs_number_int32 320 -> 224 native B |

At exponents 63..83, extract modulo-2^32 bits directly from the significand.
An added positive zero preserves every value reaching the cold branch for ToInt32 and keeps cold bit computations out of the hot guard.
The original hot instruction sequence is preserved; no boxes, roots, caches, copies or capacities are added.
NaN/Infinity and values at exponent 84 or above still return zero; signed zero still becomes positive zero.

## Top 50 helpers, current candidate

Self instruction estimates come from the 20-workload instruction-event matrix.
Entry counts will be refreshed for the final candidate; N/A means unmeasured.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 8.64% | 19,056,268,148 | N/A | N/A |
| fs_get_numeric_index | 7.88% | 17,379,920,515 | N/A | N/A |
| get_variable | 5.37% | 11,857,607,477 | N/A | N/A |
| fs_bit_or | 3.64% | 8,021,406,163 | N/A | N/A |
| fs_box_number | 3.11% | 6,862,754,919 | N/A | N/A |
| get_property_or_array_value | 3.03% | 6,693,806,954 | N/A | N/A |
| fs_typedarray_set_f64_fast | 2.83% | 6,234,829,903 | N/A | N/A |
| fs_read_named_property_at | 2.82% | 6,224,986,809 | N/A | N/A |
| fs_set_numeric_number | 2.74% | 6,054,245,690 | N/A | N/A |
| fs_set_numeric_index | 2.18% | 4,819,581,116 | N/A | N/A |
| fs_typedarray_get_f64_fast | 1.74% | 3,843,742,421 | N/A | N/A |
| fs_element_split_index | 1.71% | 3,764,699,965 | N/A | N/A |
| add | 1.67% | 3,690,158,841 | N/A | N/A |
| cast_ref_to_i32_bool | 1.36% | 2,993,724,328 | N/A | N/A |
| fs_pair_add_rn_split | 1.09% | 2,395,938,491 | N/A | N/A |
| set_property_value_at | 1.00% | 2,201,699,496 | N/A | N/A |
| fs_lazy_value | 0.73% | 1,607,775,585 | N/A | N/A |
| fs_read_method_at | 0.72% | 1,595,996,332 | N/A | N/A |
| fs_call_scalar1_split | 0.71% | 1,564,750,834 | N/A | N/A |
| fs_bit_shl | 0.60% | 1,315,382,428 | N/A | N/A |
| fs_string_write | 0.56% | 1,239,414,204 | N/A | N/A |
| fs_bit_ushr | 0.54% | 1,199,919,849 | N/A | N/A |
| set_property_value_miss | 0.53% | 1,160,642,864 | N/A | N/A |
| set_property_or_array_value | 0.49% | 1,071,374,991 | N/A | N/A |
| fs_property_split_at | 0.46% | 1,025,545,663 | N/A | N/A |
| loose_equal | 0.46% | 1,018,177,022 | N/A | N/A |
| fs_pair_local_box | 0.39% | 855,292,119 | N/A | N/A |
| fs_pair_add_rr_split | 0.38% | 832,686,893 | N/A | N/A |
| fs_call_scalar0 | 0.35% | 762,780,909 | N/A | N/A |
| fs_call_scalar1 | 0.33% | 728,130,405 | N/A | N/A |
| fs_pair_add_ns_split | 0.32% | 712,616,171 | N/A | N/A |
| fs_read_named_property_miss | 0.32% | 706,666,441 | N/A | N/A |
| fs_is_uint8array | 0.32% | 705,449,583 | N/A | N/A |
| fs_pair_add_lr_split | 0.32% | 702,499,472 | N/A | N/A |
| fs_pair_add_ln_split | 0.32% | 700,308,033 | N/A | N/A |
| fs_call_scalar3 | 0.30% | 667,590,074 | N/A | N/A |
| fs_lazy_box | 0.29% | 648,389,177 | N/A | N/A |
| is_null_or_undefined | 0.29% | 645,844,733 | N/A | N/A |
| fs_bitwise | 0.29% | 640,537,592 | N/A | N/A |
| fs_bit_and | 0.28% | 621,953,643 | N/A | N/A |
| ToNumber | 0.26% | 575,292,304 | N/A | N/A |
| fs_pair_add_nr_split | 0.24% | 532,999,451 | N/A | N/A |
| propertymap_get | 0.22% | 485,026,582 | N/A | N/A |
| fs_call_scalar | 0.21% | 463,926,476 | N/A | N/A |
| fs_call_scalar2 | 0.21% | 457,349,404 | N/A | N/A |
| ToNumeric | 0.21% | 453,234,189 | N/A | N/A |
| ToPrimitive | 0.20% | 447,403,652 | N/A | N/A |
| fs_scalar_fallback | 0.20% | 443,670,828 | N/A | N/A |
| fs_pair_less_than_ne_value | 0.19% | 425,414,251 | N/A | N/A |
| fs_get_property_value_walk | 0.17% | 380,206,707 | N/A | N/A |

## Fixed-work matrix

| Workload | Before G | Current G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.9488 | 1.9487 | -0.003% |
| code-load | 5.7545 | 5.7447 | -0.170% |
| crypto | 1.1027 | 1.1026 | -0.006% |
| deltablue | 1.4575 | 1.4575 | +0.000% |
| earley-boyer | 1.2414 | 1.2414 | +0.000% |
| gbemu | 9.4039 | 9.4031 | -0.008% |
| mandreel | 57.9792 | 57.9783 | -0.002% |
| navier-stokes | 1.9812 | 1.9812 | -0.000% |
| pdfjs | 3.9033 | 3.9031 | -0.004% |
| raytrace | 1.4933 | 1.4933 | -0.000% |
| regexp | 4.4140 | 4.4140 | +0.000% |
| richards | 1.2011 | 1.2009 | -0.012% |
| splay | 4.8010 | 4.8010 | -0.000% |
| typescript | 18.3324 | 18.3321 | -0.002% |
| zlib | 135.2467 | 135.1764 | -0.052% |
| plb-binarytrees | 0.1751 | 0.1751 | -0.006% |
| plb-nbody | 0.4135 | 0.4135 | -0.000% |
| plb-spectral-norm | 0.3756 | 0.3757 | +0.000% |
| page | 0.4482 | 0.4500 | +0.406% |
| startup | 0.0268 | 0.0268 | -0.008% |

## Validation and remaining work

Exponents, mixed mantissas, boxed/unit-local conversions and coercion order pass focused CLI checks.
Prior conversion form passes six whole-module variants and six encode-checked threshold-2 cases (42 entries, 26 compilations).
Final-form whole-module and tier-0 checks are queued/rerun before handoff. No Test262 runner invoked.
Addition guard trial was discarded: native code was identical despite the different Wasm guards.
The first significand trial added common-path moves; discarded in favor of the current cold-only computation.
Raw data: target/runtime-loop-work/numbers5-*, micro-int32-sunk.
Next: the separate inline ToInt32 guard, final release/memory/preparation measurements, fresh entry counts and Zoo scores.
No resident-memory improvement established; the small-script and page RSS gap remains.
