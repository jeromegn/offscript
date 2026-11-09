# Runtime arrays lane

Session baseline 381d8098. Fixed-work matrix: precompiled private runtime and warmed units,
CPUs 20–29, perf stat instructions:u; runtime-loop host profile. Scratch stays in target/.
Frozen main CLI SHA 7093ff1356d68339 is a release build; compare release hosts separately.

## Changes

| Change | Before G | After G | Isolated change | Native helper bytes |
| --- | ---: | ---: | ---: | ---: |
| Fuse boxed linear Number stores | 249.047719 | 248.360480 | -0.276% | 1,944→3,840 |
| Inline ToUint8Clamp | 248.360480 | 248.148670 | -0.085% | summed store helpers -96 |

Three-run micro medians: large typed stores **-1.55%**, small typed stores **+0.22%**,
ordinary Array stores unchanged. Clamped-store micros: large **-1.00%**, small **-2.40%**. Fixed linear views share the already validated unboxed
store path; small, tracking, shared, detached and unusual accesses keep the general fallback.
The whole-runtime native text and cwasm allocation remain 8,585,216 / 12,267,616 bytes;
Wasm grows 343 bytes from the session baseline. No guest allocations, copies, cache roots or retained capacity added.
No memory reduction claimed. Page counts alternate by ~5M; do not interpret its small delta.

## Fixed-work matrix

| Workload | Before G | After G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.923120 | 1.923114 | -0.000% |
| code-load | 5.741225 | 5.752943 | +0.204% |
| crypto | 1.102983 | 1.105944 | +0.268% |
| deltablue | 1.455465 | 1.455461 | -0.000% |
| earley-boyer | 1.150698 | 1.150680 | -0.002% |
| gbemu | 9.412191 | 9.390140 | -0.234% |
| mandreel | 57.059704 | 56.535805 | -0.918% |
| navier-stokes | 1.980397 | 1.991955 | +0.584% |
| pdfjs | 3.840509 | 3.835853 | -0.121% |
| raytrace | 1.500570 | 1.500560 | -0.001% |
| regexp | 4.414856 | 4.414862 | +0.000% |
| richards | 1.202740 | 1.202739 | -0.000% |
| splay | 4.009590 | 4.009581 | -0.000% |
| typescript | 17.567226 | 17.567201 | -0.000% |
| zlib | 135.256955 | 134.886616 | -0.274% |
| plb-binarytrees | 0.172999 | 0.172996 | -0.002% |
| plb-nbody | 0.411307 | 0.411314 | +0.002% |
| plb-spectral-norm | 0.375569 | 0.375559 | -0.003% |
| page | 0.442881 | 0.438611 | -0.964% |
| startup | 0.026734 | 0.026736 | +0.005% |

## Top 50 runtime helpers

Sampled self-instruction estimates; calls and instructions/call unavailable. Inlining moves
attribution. Artifacts: target/runtime-loop-work/arrays-s5-clamp/.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_element_int32_index | 8.77% | 19,194,365,451 |
| fs_get_numeric_index | 7.36% | 16,105,194,222 |
| get_variable | 5.60% | 12,265,447,095 |
| fs_scalar_body_a1-1 | 5.24% | 11,460,688,143 |
| fs_scalar_body_a8-1 | 4.69% | 10,257,807,492 |
| fs_box_number | 3.97% | 8,692,268,730 |
| get_property_or_array_value | 3.88% | 8,492,408,457 |
| fs_read_named_property_at | 3.09% | 6,764,891,533 |
| fs_bit_or | 3.07% | 6,721,682,632 |
| fs_set_numeric_index | 2.48% | 5,429,754,914 |
| fs_set_numeric_number | 2.47% | 5,398,773,708 |
| fs_scalar_body_a6-1 | 2.28% | 4,996,447,318 |
| fs_element_split_index | 2.09% | 4,585,535,163 |
| fs_local_fs_unboxed_fs_bit_or_6 | 1.96% | 4,284,820,037 |
| fs_typedarray_set_f64_fast | 1.46% | 3,187,610,376 |
| fs_typedarray_get_f64_fast | 1.36% | 2,984,702,764 |
| add | 1.30% | 2,853,303,538 |
| fs_scalar_body_a3-1 | 1.26% | 2,759,814,903 |
| fs_scalar_body_bc-1 | 1.19% | 2,594,039,345 |
| cast_ref_to_i32_bool | 1.08% | 2,371,389,781 |
| fs_local_fs_unboxed_sub_2 | 1.08% | 2,365,988,179 |
| fs_local_fs_unboxed_fs_bit_or_2 | 1.01% | 2,206,345,602 |
| set_property_value_at | 0.93% | 2,045,794,984 |
| fs_lazy_value | 0.88% | 1,918,347,603 |
| wasm[0]::function[113] | 0.85% | 1,858,901,955 |
| fs_scalar_body__ZN20btAxisSweep3InternalItE11sortMinDownEitP12btDispatcherb-1 | 0.77% | 1,684,650,258 |
| is_null_or_undefined | 0.74% | 1,629,048,184 |
| fs_local_fs_unboxed_fs_bit_shr_2 | 0.74% | 1,611,530,800 |
| fs_call_scalar1_split | 0.73% | 1,607,267,244 |
| fs_pair_add_ns_split | 0.72% | 1,585,845,447 |
| fs_pair_add_rn_split | 0.68% | 1,496,623,641 |
| fs_read_method_at | 0.67% | 1,475,184,781 |
| fs_bit_shl | 0.65% | 1,431,864,640 |
| fs_scalar_body_uint-1 | 0.65% | 1,426,886,464 |
| fs_local_fs_unboxed_fs_bit_shr_6 | 0.65% | 1,424,124,167 |
| fs_bit_ushr | 0.62% | 1,361,235,716 |
| fs_string_write | 0.62% | 1,348,370,941 |
| fs_local_fs_unboxed_fs_bit_and_2 | 0.60% | 1,322,625,556 |
| fs_scalar_body__ZN20btAxisSweep3InternalItE11sortMaxDownEitP12btDispatcherb-1 | 0.52% | 1,143,051,786 |
| fs_call_scalar0 | 0.49% | 1,071,636,456 |
| fs_local_fs_unboxed_fs_bit_and_9 | 0.47% | 1,039,348,707 |
| fs_local_fs_unboxed_fs_bit_and_6 | 0.46% | 1,008,839,704 |
| set_property_or_array_value | 0.45% | 974,295,474 |
| set_property_value_miss | 0.44% | 960,789,797 |
| fs_scalar_body_bh-1 | 0.43% | 947,411,388 |
| fs_property_split_at | 0.40% | 879,212,983 |
| fs_local_fs_unboxed_fs_bit_xor_1 | 0.38% | 830,326,238 |
| fs_scalar_body_bb-1 | 0.36% | 795,994,187 |
| fs_local_fs_unboxed_fs_bit_shl_2 | 0.34% | 753,877,598 |
| fs_call_scalar3 | 0.34% | 750,406,005 |

## Validation and next

Six whole-module regressions passed (boxed/unboxed linear stores and exhaustive clamp ties,
default/unoptimized).
The boxed regression also passes the direct CLI with FERROSCRIPT_CHECK_ENCODE=1.
Threshold-2 filtered corpus and independent-inf coverage are queued; no Test262 runs.
QuickJS probe passes the new test except its NaN/infinite-index expectations: the probe
creates an own NaN property on Int8Array, reproduced independently. It is not that oracle.
agents.py check passes. Release matrix, page/startup memory and preparation checks pending.
Next: inspect i16 linear loads/stores (the generic Number path currently excludes every two-byte kind).
