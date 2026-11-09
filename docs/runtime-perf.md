# Numeric runtime performance

Current session starts at b5210120, after resolving the requested trunk merge.
Shared host; all instruction counts use ready runtimes and primed units on CPUs 20–29.
Runtime-loop and release process counts are never compared directly.

## Current batch

| Step | Isolated evidence |
| --- | --- |
| 414b4052 | Added addition and wide ToInt32 fixed-work drivers and regressions |
| cfe393f2: ToInt32 significand extraction | 7–8 instructions saved/large conversion; common driver flat |
| Inline ToInt32 bit guard | 251.619602 -> 249.514777G (-0.8365%); unboxed driver ~3 instructions/iteration saved |
| ToNumeric Number bypass | 249.514777 -> 249.005352G (-0.2042%); Number/string driver saves ~98 instructions/iteration |
| ToNumeric BigInt bypass | 249.005352 -> 249.072093G (+0.0268%); BigInt driver -254 instructions/iteration |
| Current matrix | 251.700268 -> 249.514777G (-0.8683%) |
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
| fs_get_numeric_index | 8.39% | 18,344,621,982 | N/A | N/A |
| fs_element_int32_index | 7.88% | 17,231,202,213 | N/A | N/A |
| get_variable | 5.17% | 11,295,321,995 | N/A | N/A |
| get_property_or_array_value | 3.55% | 7,757,607,801 | N/A | N/A |
| fs_bit_or | 3.49% | 7,630,018,137 | N/A | N/A |
| fs_box_number | 3.10% | 6,774,746,292 | N/A | N/A |
| fs_read_named_property_at | 2.88% | 6,297,938,021 | N/A | N/A |
| fs_typedarray_set_f64_fast | 2.60% | 5,686,700,766 | N/A | N/A |
| fs_set_numeric_number | 2.51% | 5,483,225,694 | N/A | N/A |
| fs_set_numeric_index | 2.39% | 5,233,782,186 | N/A | N/A |
| fs_element_split_index | 2.22% | 4,858,512,723 | N/A | N/A |
| fs_typedarray_get_f64_fast | 1.86% | 4,076,418,682 | N/A | N/A |
| add | 1.51% | 3,303,228,073 | N/A | N/A |
| set_property_value_at | 1.05% | 2,298,918,441 | N/A | N/A |
| cast_ref_to_i32_bool | 1.05% | 2,288,583,607 | N/A | N/A |
| fs_pair_add_rn_split | 0.81% | 1,777,189,872 | N/A | N/A |
| fs_lazy_value | 0.74% | 1,611,280,850 | N/A | N/A |
| fs_read_method_at | 0.67% | 1,471,318,621 | N/A | N/A |
| set_property_or_array_value | 0.64% | 1,406,233,897 | N/A | N/A |
| fs_call_scalar1_split | 0.62% | 1,361,295,054 | N/A | N/A |
| fs_bit_shl | 0.61% | 1,326,425,111 | N/A | N/A |
| fs_string_write | 0.59% | 1,278,952,209 | N/A | N/A |
| fs_property_split_at | 0.56% | 1,232,253,189 | N/A | N/A |
| fs_pair_add_ns_split | 0.55% | 1,197,429,666 | N/A | N/A |
| fs_pair_add_ln_split | 0.41% | 902,947,054 | N/A | N/A |
| set_property_value_miss | 0.36% | 794,644,696 | N/A | N/A |
| fs_lazy_box | 0.36% | 785,363,161 | N/A | N/A |
| fs_call_scalar1 | 0.36% | 777,450,390 | N/A | N/A |
| sub | 0.35% | 774,104,701 | N/A | N/A |
| fs_call_scalar0 | 0.35% | 765,968,279 | N/A | N/A |
| loose_equal | 0.34% | 735,307,517 | N/A | N/A |
| fs_pair_local_box | 0.33% | 728,873,103 | N/A | N/A |
| fs_read_named_property_miss | 0.33% | 725,853,641 | N/A | N/A |
| fs_bit_ushr | 0.32% | 708,751,062 | N/A | N/A |
| fs_is_uint8array | 0.32% | 692,217,844 | N/A | N/A |
| is_null_or_undefined | 0.31% | 678,524,421 | N/A | N/A |
| ToNumeric | 0.29% | 631,736,039 | N/A | N/A |
| fs_pair_add_lr_split | 0.29% | 631,605,504 | N/A | N/A |
| fs_bitwise | 0.28% | 608,545,890 | N/A | N/A |
| ToPrimitive | 0.27% | 598,708,607 | N/A | N/A |
| ToNumber | 0.27% | 593,508,722 | N/A | N/A |
| fs_bit_and | 0.26% | 570,491,735 | N/A | N/A |
| fs_call_scalar3 | 0.26% | 568,550,106 | N/A | N/A |
| fs_pair_add_rr_split | 0.25% | 552,376,476 | N/A | N/A |
| fs_call_scalar | 0.25% | 539,857,076 | N/A | N/A |
| is_primitive | 0.24% | 530,041,072 | N/A | N/A |
| fs_call_scalar2 | 0.18% | 403,302,046 | N/A | N/A |
| fs_pair_mul_rr_split | 0.18% | 389,853,065 | N/A | N/A |
| fs_scalar_fallback | 0.18% | 386,846,462 | N/A | N/A |
| fs_new_literal | 0.18% | 384,511,472 | N/A | N/A |

## Fixed-work matrix

| Workload | Before G | Current G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.9488 | 1.9484 | -0.019% |
| code-load | 5.7545 | 5.7547 | +0.003% |
| crypto | 1.1027 | 1.0909 | -1.066% |
| deltablue | 1.4575 | 1.4575 | -0.000% |
| earley-boyer | 1.2414 | 1.2414 | -0.000% |
| gbemu | 9.4039 | 9.3907 | -0.141% |
| mandreel | 57.9792 | 57.4837 | -0.855% |
| navier-stokes | 1.9812 | 1.9804 | -0.045% |
| pdfjs | 3.9033 | 3.8971 | -0.158% |
| raytrace | 1.4933 | 1.4933 | -0.000% |
| regexp | 4.4140 | 4.4134 | -0.012% |
| richards | 1.2011 | 1.2008 | -0.023% |
| splay | 4.8010 | 4.8014 | +0.008% |
| typescript | 18.3324 | 18.3229 | -0.052% |
| zlib | 135.2467 | 133.5980 | -1.219% |
| plb-binarytrees | 0.1751 | 0.1751 | -0.005% |
| plb-nbody | 0.4135 | 0.4135 | +0.001% |
| plb-spectral-norm | 0.3756 | 0.3741 | -0.424% |
| page | 0.4482 | 0.4507 | +0.556% |
| startup | 0.0268 | 0.0268 | +0.007% |

## Validation and remaining work

Exponents, mixed mantissas, boxed/unit-local conversions and coercion order pass focused CLI checks.
Prior conversion form passes six whole-module variants and six encode-checked threshold-2 cases (42 entries, 26 compilations).
Current whole-module selection: six variants pass. Encode-checked threshold-2 selection: six variants pass (30 entries, 18 compilations). No Test262 runner invoked.
Addition guard trial was discarded: native code was identical despite the different Wasm guards.
The first significand trial added common-path moves; discarded in favor of the current cold-only computation.
Raw data: target/runtime-loop-work/numbers5-*, micro-{int32-sunk,inline,tonumeric}.
Next: final release/memory/preparation measurements, fresh entry counts and Zoo scores.
BigInt follow-up costs 6–16 extra instructions per mixed Number iteration versus the Number-only guard, while retaining an 82–103 instruction saving versus baseline; BigInt pairs save 224 versus baseline.
No resident-memory improvement established; the small-script and page RSS gap remains.
