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
| Object-first boxed stores | 245.204520 | 245.037264 | -0.068% | runtime text unchanged |
| Object-first boxed reads | 245.037264 | 242.929144 | -0.860% | read helper -56 |

Total lane-only **-2.457%**.

Three-run micro medians: large typed stores **-1.55%**, small typed stores **+0.22%**,
ordinary Array stores unchanged. Clamped-store micros: large **-1.00%**, small **-2.40%**. Fixed linear views share the already validated unboxed
store path; i16 load/store micro **-2.60%** large / **+0.04%** small.
Small, tracking, shared, detached and unusual accesses keep the general fallback.
The final whole-runtime native text/cwasm allocations match baseline: 8,585,216 / 12,267,616;
Wasm grows 644 bytes from the session baseline. No guest allocations, copies, cache roots or retained capacity added.
Object-first store micros: typed large **-0.22%**, small **-0.45%**; Array **+1.06%**.
Navier-stokes +0.18% versus Mandreel -0.27%; retained for measured matrix benefit.
Object-first read micros: typed **-1.25%**, Array **+1.06%**, arguments **-0.27%**.
No memory reduction claimed. Page counts alternate by ~5M; do not interpret its small delta.

## Fixed-work matrix

| Workload | Before G | After G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.923120 | 1.927646 | +0.235% |
| code-load | 5.741225 | 5.741332 | +0.002% |
| crypto | 1.102983 | 1.098733 | -0.385% |
| deltablue | 1.455465 | 1.455609 | +0.010% |
| earley-boyer | 1.150698 | 1.152126 | +0.124% |
| gbemu | 9.412191 | 9.320564 | -0.973% |
| mandreel | 57.059704 | 53.170204 | -6.817% |
| navier-stokes | 1.980397 | 1.986777 | +0.322% |
| pdfjs | 3.840509 | 3.832223 | -0.216% |
| raytrace | 1.500570 | 1.501369 | +0.053% |
| regexp | 4.414856 | 4.425457 | +0.240% |
| richards | 1.202740 | 1.203277 | +0.045% |
| splay | 4.009590 | 4.009588 | -0.000% |
| typescript | 17.567226 | 17.575032 | +0.044% |
| zlib | 135.256955 | 133.097102 | -1.597% |
| plb-binarytrees | 0.172999 | 0.173003 | +0.002% |
| plb-nbody | 0.411307 | 0.413872 | +0.624% |
| plb-spectral-norm | 0.375569 | 0.375531 | -0.010% |
| page | 0.442881 | 0.442953 | +0.016% |
| startup | 0.026734 | 0.026746 | +0.045% |

## Top 50 runtime helpers

Sampled self-instruction estimates; calls and instructions/call unavailable. Inlining moves
attribution. Artifacts: target/runtime-loop-work/arrays-s5-object-read/.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_element_int32_index | 8.60% | 18,351,792,772 |
| fs_get_numeric_index | 6.66% | 14,212,439,279 |
| fs_scalar_body_a1-1 | 5.20% | 11,093,880,054 |
| get_variable | 4.64% | 9,902,019,119 |
| get_property_or_array_value | 4.47% | 9,549,483,587 |
| fs_scalar_body_a8-1 | 4.45% | 9,505,916,173 |
| fs_box_number | 4.19% | 8,950,647,840 |
| fs_set_numeric_number | 3.62% | 7,730,532,230 |
| fs_read_named_property_at | 3.28% | 7,002,457,533 |
| fs_set_numeric_index | 2.92% | 6,235,365,146 |
| fs_bit_or | 2.90% | 6,189,762,688 |
| fs_scalar_body_a6-1 | 2.45% | 5,239,672,854 |
| fs_element_split_index | 2.25% | 4,807,243,690 |
| fs_local_fs_unboxed_fs_bit_or_6 | 2.12% | 4,534,798,833 |
| add | 1.45% | 3,084,533,691 |
| fs_scalar_body_bc-1 | 1.26% | 2,682,124,195 |
| cast_ref_to_i32_bool | 1.20% | 2,570,323,428 |
| fs_local_fs_unboxed_sub_2 | 1.12% | 2,387,508,646 |
| fs_local_fs_unboxed_fs_bit_or_2 | 1.11% | 2,364,214,822 |
| fs_scalar_body_a3-1 | 1.09% | 2,320,460,595 |
| set_property_value_at | 1.01% | 2,154,547,025 |
| fs_pair_add_rn_split | 0.87% | 1,846,884,864 |
| wasm[0]::function[113] | 0.80% | 1,701,892,598 |
| fs_pair_add_ns_split | 0.77% | 1,652,351,707 |
| fs_scalar_body__ZN20btAxisSweep3InternalItE11sortMinDownEitP12btDispatcherb-1 | 0.77% | 1,643,018,561 |
| fs_lazy_value | 0.77% | 1,642,844,093 |
| fs_read_method_at | 0.71% | 1,517,807,534 |
| is_null_or_undefined | 0.71% | 1,515,467,377 |
| fs_bit_ushr | 0.70% | 1,486,743,051 |
| fs_call_scalar1_split | 0.66% | 1,409,642,486 |
| fs_property_split_at | 0.65% | 1,389,773,167 |
| fs_pair_add_lr_split | 0.65% | 1,378,005,589 |
| set_property_or_array_value | 0.61% | 1,310,420,832 |
| fs_is_uint8array | 0.60% | 1,287,367,229 |
| fs_string_write | 0.55% | 1,184,519,245 |
| fs_local_fs_unboxed_fs_bit_shr_6 | 0.55% | 1,177,378,970 |
| fs_scalar_body__ZN20btAxisSweep3InternalItE11sortMaxDownEitP12btDispatcherb-1 | 0.55% | 1,167,652,873 |
| fs_bit_shl | 0.55% | 1,163,791,829 |
| fs_local_fs_unboxed_fs_bit_shr_2 | 0.53% | 1,132,245,675 |
| fs_pair_add_ln_split | 0.52% | 1,109,391,104 |
| fs_local_fs_unboxed_fs_bit_and_2 | 0.51% | 1,082,575,252 |
| loose_equal | 0.51% | 1,081,548,081 |
| fs_scalar_body_uint-1 | 0.44% | 942,436,390 |
| fs_call_scalar0 | 0.44% | 930,919,975 |
| fs_local_fs_unboxed_fs_bit_xor_1 | 0.43% | 917,389,647 |
| fs_pair_add_rr_split | 0.40% | 862,478,909 |
| fs_scalar_body_bb-1 | 0.40% | 854,841,957 |
| fs_local_fs_unboxed_fs_bit_shl_2 | 0.39% | 837,438,753 |
| fs_local_fs_unboxed_fs_bit_and_9 | 0.37% | 783,531,601 |
| fs_read_named_property_miss | 0.36% | 776,699,503 |

## Validation and next

Eight whole-module executions passed (boxed/unboxed linear stores, exhaustive clamp ties,
and signed/unsigned i16 boundary/floating-kind fallbacks; default/unoptimized).
The boxed regression also passes the direct CLI with FERROSCRIPT_CHECK_ENCODE=1.
Correctly filtered independent-inf corpus: 14 cases, zero regressions. Threshold-2 queued; no Test262 cases.
A misplaced wrapper filter ran ignored diagnostics (9 fixture/env failures); the intended
10-case corpus passed. Stopped the second broad invocation, then moved filters after --.
QuickJS probe passes the new test except its NaN/infinite-index expectations: the probe
creates an own NaN property on Int8Array, reproduced independently. It is not that oracle.
agents.py check passes. Release matrix, page/startup memory and preparation checks pending.
Boxed-store general semantics also pass the encode-checked CLI.
Boxed-read general semantics pass the encode-checked CLI.
Next: finish release validation, page/startup memory, preparation and timed Zoo scores.
Earlier brand-cast experiment emitted identical native code; do not repeat it.
