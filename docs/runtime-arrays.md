# Runtime arrays lane

Session baseline 381d8098. Fixed-work matrix: precompiled private runtime and warmed units,
CPUs 20–29, perf stat instructions:u; runtime-loop host profile. Scratch stays in target/.
Frozen main CLI SHA 7093ff1356d68339 is a release build; compare release hosts separately.

## Changes

| Change | Before G | After G | Isolated change | Native helper bytes |
| --- | ---: | ---: | ---: | ---: |
| Fuse boxed linear Number stores | 249.047719 | 248.360480 | -0.276% | 1,944→3,840 |

Three-run micro medians: large typed stores **-1.55%**, small typed stores **+0.22%**,
ordinary Array stores unchanged. Fixed linear views share the already validated unboxed
store path; small, tracking, shared, detached and unusual accesses keep the general fallback.
The whole-runtime native text and cwasm allocation remain 8,585,216 / 12,267,616 bytes;
Wasm grows 279 bytes. No guest allocations, copies, cache roots or retained capacity added.
No memory reduction claimed. Page counts alternate by ~5M; do not interpret its small delta.

## Fixed-work matrix

| Workload | Before G | After G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.923120 | 1.923121 | +0.000% |
| code-load | 5.741225 | 5.741067 | -0.003% |
| crypto | 1.102983 | 1.102675 | -0.028% |
| deltablue | 1.455465 | 1.455461 | -0.000% |
| earley-boyer | 1.150698 | 1.150688 | -0.001% |
| gbemu | 9.412191 | 9.414020 | +0.019% |
| mandreel | 57.059704 | 56.742840 | -0.555% |
| navier-stokes | 1.980397 | 1.980396 | -0.000% |
| pdfjs | 3.840509 | 3.842545 | +0.053% |
| raytrace | 1.500570 | 1.500572 | +0.000% |
| regexp | 4.414856 | 4.414863 | +0.000% |
| richards | 1.202740 | 1.202732 | -0.001% |
| splay | 4.009590 | 4.009580 | -0.000% |
| typescript | 17.567226 | 17.567186 | -0.000% |
| zlib | 135.256955 | 134.888327 | -0.273% |
| plb-binarytrees | 0.172999 | 0.172991 | -0.005% |
| plb-nbody | 0.411307 | 0.411312 | +0.001% |
| plb-spectral-norm | 0.375569 | 0.375584 | +0.004% |
| page | 0.442881 | 0.437793 | -1.149% |
| startup | 0.026734 | 0.026726 | -0.032% |

## Top 50 runtime helpers

Sampled self-instruction estimates; calls and instructions/call unavailable. Inlining moves
attribution. Artifacts: target/runtime-loop-work/arrays-s5-boxed-store/.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_element_int32_index | 8.08% | 17,685,625,331 |
| fs_get_numeric_index | 6.93% | 15,169,006,959 |
| get_variable | 5.86% | 12,824,344,165 |
| fs_scalar_body_a8-1 | 5.31% | 11,626,643,892 |
| fs_scalar_body_a1-1 | 5.05% | 11,066,216,778 |
| fs_box_number | 3.84% | 8,396,684,001 |
| get_property_or_array_value | 3.32% | 7,269,688,129 |
| fs_bit_or | 3.13% | 6,844,382,848 |
| fs_read_named_property_at | 2.79% | 6,099,357,280 |
| fs_set_numeric_index | 2.38% | 5,200,331,305 |
| fs_scalar_body_a6-1 | 2.37% | 5,183,209,022 |
| fs_set_numeric_number | 2.34% | 5,120,226,197 |
| fs_element_split_index | 2.30% | 5,030,573,797 |
| fs_typedarray_set_f64_fast | 1.93% | 4,223,555,770 |
| fs_local_fs_unboxed_fs_bit_or_6 | 1.75% | 3,838,724,444 |
| fs_typedarray_get_f64_fast | 1.52% | 3,337,921,978 |
| add | 1.51% | 3,304,358,085 |
| fs_scalar_body_a3-1 | 1.31% | 2,868,844,777 |
| fs_local_fs_unboxed_sub_2 | 1.24% | 2,719,783,878 |
| cast_ref_to_i32_bool | 1.17% | 2,565,144,692 |
| fs_scalar_body_bc-1 | 1.09% | 2,384,524,104 |
| fs_pair_add_ns_split | 1.07% | 2,343,617,455 |
| set_property_value_at | 1.05% | 2,292,830,524 |
| fs_scalar_body__ZN20btAxisSweep3InternalItE11sortMinDownEitP12btDispatcherb-1 | 0.98% | 2,142,092,615 |
| fs_local_fs_unboxed_fs_bit_or_2 | 0.98% | 2,139,003,188 |
| wasm[0]::function[113] | 0.85% | 1,868,907,600 |
| fs_lazy_value | 0.80% | 1,749,528,497 |
| is_null_or_undefined | 0.77% | 1,693,169,737 |
| fs_local_fs_unboxed_fs_bit_shr_2 | 0.76% | 1,669,528,467 |
| fs_read_method_at | 0.73% | 1,602,703,766 |
| fs_scalar_body__ZN20btAxisSweep3InternalItE11sortMaxDownEitP12btDispatcherb-1 | 0.73% | 1,599,187,075 |
| fs_bit_ushr | 0.73% | 1,587,236,843 |
| fs_local_fs_unboxed_fs_bit_shr_6 | 0.70% | 1,533,867,725 |
| fs_pair_add_rn_split | 0.69% | 1,509,606,092 |
| fs_string_write | 0.65% | 1,417,219,684 |
| fs_call_scalar1_split | 0.57% | 1,257,410,256 |
| fs_scalar_body_uint-1 | 0.54% | 1,178,437,452 |
| set_property_value_miss | 0.51% | 1,118,548,776 |
| fs_local_fs_unboxed_fs_bit_and_2 | 0.45% | 988,323,440 |
| fs_property_split_at | 0.44% | 969,659,670 |
| fs_local_fs_unboxed_fs_bit_xor_1 | 0.44% | 954,174,154 |
| set_property_or_array_value | 0.43% | 930,651,977 |
| fs_bit_shl | 0.42% | 921,280,613 |
| loose_equal | 0.41% | 892,959,291 |
| fs_pair_add_ln_split | 0.40% | 868,746,123 |
| fs_call_scalar0 | 0.38% | 839,000,650 |
| fs_lazy_box | 0.38% | 822,699,642 |
| IsLessThan | 0.35% | 769,389,743 |
| fs_local_fs_unboxed_fs_bit_and_9 | 0.35% | 758,573,505 |
| fs_local_fs_unboxed_fs_bit_shl_2 | 0.34% | 747,517,895 |

## Validation and next

Four whole-module regressions passed (boxed/unboxed linear stores, default/unoptimized).
The boxed regression also passes the direct CLI with FERROSCRIPT_CHECK_ENCODE=1.
Threshold-2 filtered corpus and independent-inf coverage are queued; no Test262 runs.
QuickJS probe passes the new test except its NaN/infinite-index expectations: the probe
creates an own NaN property on Int8Array, reproduced independently. It is not that oracle.
agents.py check passes. Release matrix, page/startup memory and preparation checks pending.
Next: remove general conversion dispatch from Uint8ClampedArray stores, then inspect i16
linear loads/stores (the generic Number path currently excludes every two-byte kind).
