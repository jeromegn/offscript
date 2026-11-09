# Runtime arrays lane

Current baseline: merge 651429b1; warm runtime and units; instructions:u on CPUs 20–29.
Receipts: target/runtime-loop-work/arrays-s8-* and target/arrays-s8-*.
Main probe moved during this session; subsequent runs pin the 3b5e5455b04111f5 snapshot.

## Accepted changes

8095d7e8: boxed numeric Array reads reuse the hole/prototype guard for out-of-range nonnegative exact i32 indices.
Missing-element micros: integer -9.87%, numeric -10.50–10.51%, boxed -14.76–14.82%.
Full matrix 235.759118→235.814499G (+0.023%); native text and cwasm bytes unchanged, core Wasm +7 B.
Generated split/int32 readers now handle pristine Array holes/out-of-range elements inline, checking current prototype state.
Second-step micros: missing integers -23.34–23.92%, numeric split reads -4.45–5.36%; populated numeric reads flat.
Combined integer out-of-range micros -30.90–30.91%; core Wasm +199 B total; native text remains 8,577,024 B.
Negative/fractional/larger keys, descriptor-backed properties, prototype getters and custom prototypes retain their fallback.
The inline guard adds no helper call, cache, allocation, copy, root or object field. Its generated buffer reservation includes the new text.
Default/unoptimized modules and the encode-checked threshold-2 corpus (4 variants) pass; independent-inf checks continue after the final adjustment.
The expanded regression also covers in-bounds numeric/boxed holes, NaN, signed zero, and prototype mutation.
Third-step adjustment: keep key readers compact after native code showed an extra saved register (Crypto +0.50%).
The proven-numeric-index paths retain inline missing reads and reuse populated non-Number cells before coercion.
Crypto returns to its baseline (~0.9176G); two 473-test library runs passed. Release and memory checks continue.

## Fixed-work matrix

| Workload | Baseline G | Candidate G | Delta |
| --- | ---: | ---: | ---: |
| box2d | 1.926591 | 1.926362 | -0.012% |
| code-load | 5.767797 | 5.769912 | +0.037% |
| crypto | 0.917669 | 0.917719 | +0.005% |
| deltablue | 1.459255 | 1.459254 | -0.000% |
| earley-boyer | 1.228976 | 1.228915 | -0.005% |
| gbemu | 8.868236 | 8.869964 | +0.019% |
| mandreel | 52.390550 | pending | |
| navier-stokes | 1.955290 | 1.955191 | -0.005% |
| pdfjs | 3.846284 | 3.846245 | -0.001% |
| raytrace | 1.483855 | 1.483807 | -0.003% |
| regexp | 4.410940 | 4.410342 | -0.014% |
| richards | 1.200177 | 1.200179 | +0.000% |
| splay | 5.027738 | 5.026552 | -0.024% |
| typescript | 18.493842 | 18.493550 | -0.002% |
| zlib | 125.363171 | 125.395077 | +0.025% |
| plb-binarytrees | 0.158344 | 0.158353 | +0.006% |
| plb-nbody | 0.412302 | 0.412152 | -0.036% |
| plb-spectral-norm | 0.373260 | 0.373266 | +0.002% |
| page | 0.447980 | 0.448108 | +0.029% |
| startup | 0.026864 | 0.026869 | +0.020% |

## Baseline top helpers

Current sampled self instructions; calls are uninstrumented in this receipt. Previous session entry counts are not reused.
| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_get_numeric_index | 10.00% | 20,430,067,894 | N/A | N/A |
| fs_element_int32_index | 7.56% | 15,436,349,376 | N/A | N/A |
| get_variable | 4.10% | 8,376,513,760 | N/A | N/A |
| fs_bit_or | 3.63% | 7,425,265,530 | N/A | N/A |
| get_property_or_array_value | 3.53% | 7,211,948,924 | N/A | N/A |
| fs_read_named_property_at | 3.16% | 6,454,228,974 | N/A | N/A |
| fs_set_numeric_index | 3.01% | 6,158,256,316 | N/A | N/A |
| fs_set_numeric_number | 3.01% | 6,141,026,304 | N/A | N/A |
| fs_box_number | 2.97% | 6,068,586,639 | N/A | N/A |
| fs_element_split_index | 2.05% | 4,197,438,562 | N/A | N/A |
| add | 1.62% | 3,314,938,406 | N/A | N/A |
| cast_ref_to_i32_bool | 1.00% | 2,039,618,016 | N/A | N/A |
| set_property_value_at | 0.95% | 1,938,974,653 | N/A | N/A |
| fs_call_scalar1_split | 0.88% | 1,788,801,074 | N/A | N/A |
| fs_pair_add_rn_split | 0.74% | 1,520,639,779 | N/A | N/A |
| fs_lazy_value | 0.70% | 1,427,435,242 | N/A | N/A |
| fs_string_write | 0.61% | 1,251,777,308 | N/A | N/A |
| fs_property_split_at | 0.61% | 1,248,253,489 | N/A | N/A |
| is_null_or_undefined | 0.61% | 1,246,028,992 | N/A | N/A |
| fs_read_method_at | 0.61% | 1,241,768,650 | N/A | N/A |
| fs_bit_shl | 0.61% | 1,238,980,251 | N/A | N/A |
| set_property_value_miss | 0.59% | 1,212,695,429 | N/A | N/A |
| set_property_or_array_value | 0.59% | 1,200,809,236 | N/A | N/A |
| fs_is_uint8array | 0.54% | 1,106,135,644 | N/A | N/A |
| fs_pair_add_ns_split | 0.54% | 1,096,445,057 | N/A | N/A |
| loose_equal | 0.51% | 1,050,063,875 | N/A | N/A |
| fs_lazy_box | 0.41% | 834,538,125 | N/A | N/A |
| fs_bitwise | 0.41% | 828,888,322 | N/A | N/A |
| fs_call_scalar0 | 0.40% | 820,460,450 | N/A | N/A |
| fs_call_scalar1 | 0.38% | 772,895,408 | N/A | N/A |
| fs_pair_add_ln_split | 0.38% | 770,270,237 | N/A | N/A |
| fs_pair_add_rr_split | 0.37% | 761,468,943 | N/A | N/A |
| fs_pair_local_box | 0.37% | 749,937,343 | N/A | N/A |
| fs_bit_ushr | 0.33% | 675,418,969 | N/A | N/A |
| sub | 0.30% | 621,135,861 | N/A | N/A |
| fs_read_named_property_miss | 0.30% | 619,625,682 | N/A | N/A |
| fs_call_scalar3 | 0.30% | 618,122,924 | N/A | N/A |
| ToNumeric | 0.29% | 590,941,012 | N/A | N/A |
| fs_bit_and | 0.26% | 523,685,869 | N/A | N/A |
| fs_typedarray_get_f64_fast | 0.25% | 513,565,864 | N/A | N/A |
| fs_pair_less_than_ee_value | 0.22% | 456,388,849 | N/A | N/A |
| fs_intrinsic_charCodeAt_1 | 0.22% | 450,196,468 | N/A | N/A |
| fs_get_property_value_walk | 0.22% | 448,543,134 | N/A | N/A |
| ToNumber | 0.21% | 435,531,934 | N/A | N/A |
| fs_scalar_fallback | 0.21% | 433,766,297 | N/A | N/A |
| fs_call_scalar | 0.19% | 387,448,894 | N/A | N/A |
| fs_new_literal | 0.18% | 365,616,375 | N/A | N/A |
| strict_equal | 0.18% | 359,309,486 | N/A | N/A |
| fs_pair_add_nr_split | 0.17% | 356,230,548 | N/A | N/A |
| is_false | 0.17% | 351,517,597 | N/A | N/A |

## Rejected trials and remaining work

Inlining small GC integer reads saved 7.0–7.3% in byte/int32 micros, but added a saved register and regressed Zlib ~0.25%.
A shared helper saved 5.1–5.3% in the micros, but the full matrix increased 235.759118→235.903961G (+0.061%), Zlib +0.12%; discarded.
Next: finish release matrix, preparation/page/startup memory and Zoo scores; broader brand-check codegen remains outside this lane.
The first ignored-library command misplaced its filter before --: it ran unrelated manual probes, nine lacked required inputs.
The exact filtered rerun passes. No Test262 runner or suite was run; an incidental source-audit unit test was selected by that mistake.
