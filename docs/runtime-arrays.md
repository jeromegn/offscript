# Runtime arrays lane

Session baseline 381d8098. Fixed-work matrix: precompiled private runtime and warmed units,
CPUs 20–29, perf stat instructions:u; runtime-loop host profile. Scratch stays in target/.
Frozen main CLI SHA 7093ff1356d68339 is a release build; compare release hosts separately.

## Changes

| Change | Before G | After G | Isolated change | Native helper bytes |
| --- | ---: | ---: | ---: | ---: |
| Fuse boxed linear Number stores | 249.047719 | 248.360480 | -0.276% | 1,944→3,840 |
| Inline ToUint8Clamp | 248.360480 | 248.148670 | -0.085% | summed store helpers -96 |
| Fuse linear Int16/Uint16 access | 248.148670 | 245.204520 | -1.186% | load/store helpers +1,176 |

Three-run micro medians: large typed stores **-1.55%**, small typed stores **+0.22%**,
ordinary Array stores unchanged. Clamped-store micros: large **-1.00%**, small **-2.40%**. Fixed linear views share the already validated unboxed
store path; i16 load/store micro **-2.60%** large / **+0.04%** small.
Small, tracking, shared, detached and unusual accesses keep the general fallback.
The whole-runtime native text/cwasm allocations grow 4,096 bytes to 8,589,312 / 12,271,712;
Wasm grows 644 bytes from the session baseline. No guest allocations, copies, cache roots or retained capacity added.
No memory reduction claimed. Page counts alternate by ~5M; do not interpret its small delta.

## Fixed-work matrix

| Workload | Before G | After G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.923120 | 1.923601 | +0.025% |
| code-load | 5.741225 | 5.741823 | +0.010% |
| crypto | 1.102983 | 1.098013 | -0.451% |
| deltablue | 1.455465 | 1.455470 | +0.000% |
| earley-boyer | 1.150698 | 1.150871 | +0.015% |
| gbemu | 9.412191 | 9.384262 | -0.297% |
| mandreel | 57.059704 | 54.640504 | -4.240% |
| navier-stokes | 1.980397 | 1.980067 | -0.017% |
| pdfjs | 3.840509 | 3.837572 | -0.076% |
| raytrace | 1.500570 | 1.500661 | +0.006% |
| regexp | 4.414856 | 4.416067 | +0.027% |
| richards | 1.202740 | 1.202740 | +0.000% |
| splay | 4.009590 | 4.009582 | -0.000% |
| typescript | 17.567226 | 17.567815 | +0.003% |
| zlib | 135.256955 | 133.870776 | -1.025% |
| plb-binarytrees | 0.172999 | 0.173004 | +0.003% |
| plb-nbody | 0.411307 | 0.411614 | +0.075% |
| plb-spectral-norm | 0.375569 | 0.375561 | -0.002% |
| page | 0.442881 | 0.437789 | -1.150% |
| startup | 0.026734 | 0.026730 | -0.015% |

## Top 50 runtime helpers

Sampled self-instruction estimates; calls and instructions/call unavailable. Inlining moves
attribution. Artifacts: target/runtime-loop-work/arrays-s5-i16/.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_get_numeric_index | 9.06% | 19,564,913,452 |
| fs_element_int32_index | 8.04% | 17,356,894,817 |
| fs_scalar_body_a8-1 | 4.96% | 10,703,315,037 |
| fs_scalar_body_a1-1 | 4.91% | 10,588,588,223 |
| get_variable | 4.70% | 10,153,776,377 |
| fs_box_number | 3.98% | 8,583,983,038 |
| get_property_or_array_value | 3.59% | 7,745,617,891 |
| fs_set_numeric_number | 3.30% | 7,117,591,882 |
| fs_bit_or | 3.14% | 6,769,466,549 |
| fs_set_numeric_index | 2.99% | 6,453,257,242 |
| fs_read_named_property_at | 2.92% | 6,304,325,138 |
| fs_element_split_index | 2.49% | 5,380,055,136 |
| fs_scalar_body_a6-1 | 2.26% | 4,868,904,334 |
| add | 1.68% | 3,616,233,117 |
| fs_local_fs_unboxed_fs_bit_or_6 | 1.65% | 3,551,455,745 |
| fs_scalar_body_bc-1 | 1.33% | 2,866,367,184 |
| cast_ref_to_i32_bool | 1.16% | 2,499,963,865 |
| fs_local_fs_unboxed_sub_2 | 1.14% | 2,466,255,293 |
| set_property_value_at | 1.08% | 2,334,725,826 |
| fs_scalar_body_a3-1 | 1.06% | 2,296,110,870 |
| fs_pair_add_rn_split | 0.86% | 1,858,693,577 |
| fs_pair_add_ns_split | 0.85% | 1,833,388,434 |
| wasm[0]::function[113] | 0.83% | 1,783,110,540 |
| fs_read_method_at | 0.79% | 1,711,438,420 |
| fs_scalar_body__ZN20btAxisSweep3InternalItE11sortMinDownEitP12btDispatcherb-1 | 0.79% | 1,709,409,618 |
| fs_local_fs_unboxed_fs_bit_or_2 | 0.77% | 1,672,648,651 |
| fs_local_fs_unboxed_fs_bit_shr_6 | 0.70% | 1,519,684,296 |
| fs_property_split_at | 0.70% | 1,518,104,833 |
| fs_local_fs_unboxed_fs_bit_shr_2 | 0.70% | 1,510,213,632 |
| fs_bit_ushr | 0.68% | 1,462,723,595 |
| fs_call_scalar1_split | 0.68% | 1,457,187,845 |
| fs_bit_shl | 0.66% | 1,428,899,358 |
| set_property_or_array_value | 0.65% | 1,408,503,332 |
| fs_scalar_body__ZN20btAxisSweep3InternalItE11sortMaxDownEitP12btDispatcherb-1 | 0.63% | 1,369,631,165 |
| fs_string_write | 0.62% | 1,327,798,808 |
| fs_lazy_value | 0.61% | 1,315,426,574 |
| fs_local_fs_unboxed_fs_bit_and_2 | 0.56% | 1,212,035,620 |
| loose_equal | 0.53% | 1,135,238,854 |
| fs_scalar_body_uint-1 | 0.48% | 1,033,542,604 |
| fs_is_uint8array | 0.47% | 1,015,449,241 |
| is_null_or_undefined | 0.46% | 995,400,391 |
| fs_pair_add_ln_split | 0.46% | 989,826,876 |
| fs_call_scalar0 | 0.46% | 983,664,152 |
| fs_lazy_box | 0.44% | 945,689,787 |
| set_property_value_miss | 0.42% | 916,811,095 |
| fs_scalar_body_bh-1 | 0.40% | 872,287,689 |
| fs_local_fs_unboxed_fs_bit_and_6 | 0.39% | 831,568,099 |
| fs_local_fs_unboxed_fs_bit_shl_2 | 0.35% | 749,788,727 |
| fs_scalar_body_bb-1 | 0.33% | 713,818,070 |
| fs_read_named_property_miss | 0.32% | 688,704,684 |

## Validation and next

Eight whole-module executions passed (boxed/unboxed linear stores, exhaustive clamp ties,
and signed/unsigned i16 boundary/floating-kind fallbacks; default/unoptimized).
The boxed regression also passes the direct CLI with FERROSCRIPT_CHECK_ENCODE=1.
Correctly filtered threshold-2 and independent-inf coverage are queued; no Test262 cases.
A misplaced wrapper filter ran ignored diagnostics (9 fixture/env failures); the intended
10-case corpus passed. Stopped the second broad invocation, then moved filters after --.
QuickJS probe passes the new test except its NaN/infinite-index expectations: the probe
creates an own NaN property on Int8Array, reproduced independently. It is not that oracle.
agents.py check passes. Release matrix, page/startup memory and preparation checks pending.
Next: benchmark Object-first dispatch in boxed numeric stores, then finish release validation.
Earlier brand-cast experiment emitted identical native code; do not repeat it.
