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

Three-run micro medians: large typed stores **-1.55%**, small typed stores **+0.22%**,
ordinary Array stores unchanged. Clamped-store micros: large **-1.00%**, small **-2.40%**. Fixed linear views share the already validated unboxed
store path; i16 load/store micro **-2.60%** large / **+0.04%** small.
Small, tracking, shared, detached and unusual accesses keep the general fallback.
The whole-runtime native text/cwasm allocations grow 4,096 bytes to 8,589,312 / 12,271,712;
Wasm grows 644 bytes from the session baseline. No guest allocations, copies, cache roots or retained capacity added.
Object-first store micros: typed large **-0.22%**, small **-0.45%**; Array **+1.06%**.
Navier-stokes +0.18% versus Mandreel -0.27%; retained for measured matrix benefit.
No memory reduction claimed. Page counts alternate by ~5M; do not interpret its small delta.

## Fixed-work matrix

| Workload | Before G | After G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.923120 | 1.924000 | +0.046% |
| code-load | 5.741225 | 5.753447 | +0.213% |
| crypto | 1.102983 | 1.098224 | -0.432% |
| deltablue | 1.455465 | 1.455538 | +0.005% |
| earley-boyer | 1.150698 | 1.150909 | +0.018% |
| gbemu | 9.412191 | 9.379854 | -0.344% |
| mandreel | 57.059704 | 54.493703 | -4.497% |
| navier-stokes | 1.980397 | 1.983650 | +0.164% |
| pdfjs | 3.840509 | 3.835268 | -0.136% |
| raytrace | 1.500570 | 1.500658 | +0.006% |
| regexp | 4.414856 | 4.416341 | +0.034% |
| richards | 1.202740 | 1.203270 | +0.044% |
| splay | 4.009590 | 4.009590 | +0.000% |
| typescript | 17.567226 | 17.569554 | +0.013% |
| zlib | 135.256955 | 133.832598 | -1.053% |
| plb-binarytrees | 0.172999 | 0.172996 | -0.002% |
| plb-nbody | 0.411307 | 0.411614 | +0.075% |
| plb-spectral-norm | 0.375569 | 0.375533 | -0.010% |
| page | 0.442881 | 0.443791 | +0.205% |
| startup | 0.026734 | 0.026725 | -0.034% |

## Top 50 runtime helpers

Sampled self-instruction estimates; calls and instructions/call unavailable. Inlining moves
attribution. Artifacts: target/runtime-loop-work/arrays-s5-object-store/.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_get_numeric_index | 9.64% | 20,786,928,197 |
| fs_element_int32_index | 8.95% | 19,298,598,093 |
| fs_scalar_body_a1-1 | 5.06% | 10,917,794,067 |
| fs_scalar_body_a8-1 | 4.85% | 10,469,308,277 |
| get_variable | 4.26% | 9,193,356,881 |
| fs_box_number | 3.42% | 7,387,273,321 |
| get_property_or_array_value | 3.33% | 7,174,341,038 |
| fs_set_numeric_number | 3.30% | 7,108,468,573 |
| fs_bit_or | 3.20% | 6,906,305,304 |
| fs_set_numeric_index | 3.00% | 6,481,418,896 |
| fs_read_named_property_at | 2.82% | 6,089,571,843 |
| fs_scalar_body_a6-1 | 2.30% | 4,960,918,370 |
| fs_local_fs_unboxed_fs_bit_or_6 | 2.11% | 4,555,008,815 |
| fs_element_split_index | 1.86% | 4,007,223,596 |
| add | 1.73% | 3,722,019,830 |
| cast_ref_to_i32_bool | 1.27% | 2,739,384,275 |
| set_property_value_at | 1.17% | 2,529,365,974 |
| fs_scalar_body_bc-1 | 1.16% | 2,495,439,568 |
| fs_scalar_body_a3-1 | 1.08% | 2,325,733,238 |
| fs_pair_add_rn_split | 1.00% | 2,157,736,092 |
| fs_read_method_at | 0.87% | 1,877,579,317 |
| fs_lazy_value | 0.87% | 1,875,384,082 |
| fs_scalar_body__ZN20btAxisSweep3InternalItE11sortMinDownEitP12btDispatcherb-1 | 0.83% | 1,800,356,199 |
| fs_local_fs_unboxed_fs_bit_or_2 | 0.77% | 1,664,543,549 |
| wasm[0]::function[113] | 0.73% | 1,569,211,150 |
| fs_scalar_body__ZN20btAxisSweep3InternalItE11sortMaxDownEitP12btDispatcherb-1 | 0.69% | 1,487,984,891 |
| fs_bit_ushr | 0.67% | 1,437,370,803 |
| set_property_or_array_value | 0.66% | 1,434,330,381 |
| fs_local_fs_unboxed_fs_bit_shr_2 | 0.64% | 1,373,014,400 |
| fs_call_scalar1_split | 0.61% | 1,305,481,800 |
| fs_property_split_at | 0.60% | 1,292,975,755 |
| fs_bit_shl | 0.60% | 1,284,131,563 |
| fs_local_fs_unboxed_fs_bit_shr_6 | 0.58% | 1,249,301,625 |
| fs_local_fs_unboxed_sub_2 | 0.58% | 1,248,524,624 |
| fs_scalar_body_uint-1 | 0.56% | 1,208,103,415 |
| fs_string_write | 0.54% | 1,174,898,340 |
| fs_pair_add_ns_split | 0.53% | 1,137,554,752 |
| loose_equal | 0.51% | 1,105,953,446 |
| fs_is_uint8array | 0.50% | 1,075,930,961 |
| fs_local_fs_unboxed_fs_bit_and_2 | 0.49% | 1,065,609,623 |
| fs_pair_local_box | 0.47% | 1,006,720,752 |
| fs_local_fs_unboxed_fs_bit_shl_2 | 0.46% | 987,642,225 |
| set_property_value_miss | 0.45% | 979,865,520 |
| IsLessThan | 0.45% | 972,545,457 |
| fs_local_fs_unboxed_fs_bit_xor_1 | 0.44% | 941,218,640 |
| fs_local_fs_unboxed_fs_bit_and_6 | 0.43% | 925,252,023 |
| is_null_or_undefined | 0.43% | 920,056,139 |
| fs_call_scalar0 | 0.41% | 888,119,578 |
| fs_pair_add_ln_split | 0.41% | 887,915,115 |
| fs_scalar_body_bh-1 | 0.38% | 819,607,026 |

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
Next: benchmark Object-first boxed reads, then finish release validation.
Earlier brand-cast experiment emitted identical native code; do not repeat it.
