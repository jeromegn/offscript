# Runtime arrays lane

Session baseline: c3e49f59 (integrator merge). Runtime-loop binaries and ready runtime/unit caches;
fixed work on CPUs 20–29, perf stat instructions:u; no Test262. Main CLI SHA: 7093ff1356d68339.

## Stable changes

| Change | Before G | After G | Isolated change | Native evidence |
| --- | ---: | ---: | ---: | --- |
| Boxed numeric stores: fused casts/exact index/single old-cell load | 257.869915 | 257.489862 | -0.147% | 2,080→1,796 bytes |

Earlier wins remain: 8a1ede65 fused int32 reads; 911261d2 boxed numeric reads;
fbeb957a signed view indices; 3b36ae7b linear number stores, plus six older Array optimizations.
Mixed boxed-store micro (4M writes), CPU 26, three medians: 6.661197→6.477188G (-2.762%).
No layout changes, new allocations, copies, caches, roots or retention. Numeric-to-boxed fallback still
materializes cells when needed; holes/prototypes, callbacks, frozen state and coercions keep general handling.

## Fixed-work matrix

| Workload | Main G | Session before G | Current G | Isolated change |
| --- | ---: | ---: | ---: | ---: |
| box2d | 1.9402 | 1.9478 | 1.9473 | -0.028% |
| code-load | 5.3283 | 5.7533 | 5.7639 | +0.184% |
| crypto | 1.1446 | 1.1174 | 1.1174 | +0.002% |
| deltablue | 1.4758 | 1.4780 | 1.4778 | -0.012% |
| earley-boyer | 1.1494 | 1.1569 | 1.1568 | -0.009% |
| gbemu | 9.6591 | 9.5531 | 9.5387 | -0.151% |
| mandreel | 61.0618 | 60.0306 | 59.7538 | -0.461% |
| navier-stokes | 2.1365 | 2.0112 | 2.0082 | -0.150% |
| pdfjs | 3.7484 | 3.9284 | 3.9217 | -0.169% |
| raytrace | 1.5275 | 1.5295 | 1.5295 | -0.001% |
| regexp | 4.4433 | 4.4437 | 4.4432 | -0.012% |
| richards | 1.2152 | 1.2170 | 1.2166 | -0.037% |
| splay | 4.0157 | 4.0173 | 4.0173 | -0.000% |
| typescript | 17.6046 | 17.6880 | 17.6835 | -0.025% |
| zlib | 148.0177 | 140.5559 | 140.4717 | -0.060% |
| plb-binarytrees | 0.1728 | 0.1737 | 0.1737 | +0.003% |
| plb-nbody | 0.4191 | 0.4186 | 0.4186 | -0.002% |
| plb-spectral-norm | 0.3849 | 0.3796 | 0.3796 | -0.009% |
| page | 0.3434 | 0.4432 | 0.4438 | +0.151% |
| startup | 0.0261 | 0.0268 | 0.0267 | -0.071% |

Main is release; current is runtime-loop. Exact process deltas isolate this session; main comparisons
include host optimization differences. Final release validation will separate those effects.

## Current top 50

Sampled self estimates; calls/instructions per call N/A. Artifacts: target/runtime-loop-work/arrays-boxed-store/.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_get_numeric_index | 6.05% | 13,771,090,425 |
| get_variable | 4.53% | 10,319,973,200 |
| fs_bit_or | 4.27% | 9,724,685,693 |
| fs_typedarray_get_f64_fast | 3.95% | 8,998,335,123 |
| get_property_or_array_value | 3.32% | 7,561,631,139 |
| fs_box_number | 2.92% | 6,653,071,072 |
| fs_read_named_property_at | 2.92% | 6,651,223,597 |
| fs_set_numeric_number | 2.41% | 5,484,304,049 |
| fs_set_numeric_index | 2.40% | 5,463,915,138 |
| fs_typedarray_set_f64_fast | 2.33% | 5,300,956,982 |
| fs_call_scalar_split | 1.99% | 4,533,867,409 |
| fs_element_split_index | 1.73% | 3,940,948,761 |
| add | 1.45% | 3,291,732,576 |
| fs_pair_add_rn_split | 1.11% | 2,530,831,473 |
| cast_ref_to_i32_bool | 1.06% | 2,408,827,710 |
| set_property_value_at | 0.99% | 2,252,390,996 |
| fs_lazy_value | 0.80% | 1,832,585,599 |
| fs_bit_ushr | 0.71% | 1,628,710,695 |
| fs_bit_shl | 0.61% | 1,395,870,268 |
| fs_string_write | 0.60% | 1,376,612,003 |
| fs_read_method_at | 0.59% | 1,337,995,451 |
| fs_pair_add_ns_split | 0.56% | 1,280,419,885 |
| fs_property_split_at | 0.55% | 1,253,776,447 |
| set_property_or_array_value | 0.54% | 1,230,270,909 |
| is_null_or_undefined | 0.49% | 1,108,596,010 |
| fs_pair_add_ln_split | 0.46% | 1,055,797,883 |
| set_property_value_miss | 0.42% | 951,077,612 |
| loose_equal | 0.40% | 919,230,739 |
| fs_is_uint8array | 0.40% | 915,007,327 |
| fs_bitwise | 0.39% | 896,413,647 |
| IsLessThan | 0.37% | 845,576,870 |
| fs_pair_local_box | 0.36% | 829,724,464 |
| fs_lazy_box | 0.36% | 810,255,764 |
| fs_read_named_property_miss | 0.34% | 776,446,426 |
| fs_bit_and | 0.33% | 744,560,163 |
| fs_pair_add_rr_split | 0.32% | 723,922,006 |
| fs_call_scalar0 | 0.31% | 715,535,006 |
| fs_call_scalar1 | 0.31% | 700,900,394 |
| ToPrimitive | 0.31% | 695,977,869 |
| fs_pair_add_lr_split | 0.28% | 646,135,611 |
| ToNumeric | 0.28% | 635,387,864 |
| fs_call_scalar3 | 0.23% | 522,263,952 |
| fs_call_scalar | 0.22% | 508,849,742 |
| ToNumber | 0.22% | 491,152,371 |
| sub | 0.20% | 452,972,601 |
| fs_pair_add_nr_split | 0.19% | 440,429,703 |
| is_false | 0.17% | 377,653,554 |
| fs_get_property_value_walk | 0.16% | 375,365,258 |
| fs_call_scalar2 | 0.16% | 371,226,394 |

## Validation and memory

Focused whole-module default/unoptimized: 12 passed, zero failures. Candidate CLI regression passes.
Encode-checked threshold-2 store corpus is queued. No Test262 invoked.
Runtime get/set numeric key cases cover saturation, -0, fractions, NaN, large keys, setters,
identity, frozen cells, arguments aliasing, typed coercion and BigInt rejection.
Release/loop native-code identity, page memory, startup and Zoo checks will be repeated for this batch.
Previous session found no established resident-memory improvement; this change targets executed instructions.

## Prior session Zoo scores (not rerun yet)

Original Octane harness, CPU 15 under both measurement locks, shared host;
ready runtime and primed units, three-run medians. Artifacts: target/arrays-zoo-session2-c15/.

| Score | QuickJS | Default | Default / Q | Tiered | Tiered / Q |
| --- | ---: | ---: | ---: | ---: | ---: |
| Richards | 1130 | 2023 | 1.790 | 1816 | 1.607 |
| DeltaBlue | 1171 | 1982 | 1.693 | 1907 | 1.629 |
| Crypto | 1224 | 2665 | 2.177 | 2587 | 2.114 |
| RayTrace | 2547 | 4099 | 1.609 | 3833 | 1.505 |
| EarleyBoyer | 2833 | 7208 | 2.544 | 6274 | 2.215 |
| RegExp | 413 | 872 | 2.111 | 789 | 1.910 |
| Splay | 3375 | 6078 | 1.801 | 5819 | 1.724 |
| SplayLatency | 9219 | 4565 | 0.495 | 4511 | 0.489 |
| NavierStokes | 1821 | 5639 | 3.097 | 3652 | 2.005 |
| PdfJS | 5483 | 7773 | 1.418 | 4338 | 0.791 |
| Mandreel | 1016 | 1097 | 1.080 | 918 | 0.904 |
| MandreelLatency | 6155 | 8670 | 1.409 | 3089 | 0.502 |
| Gameboy | 8273 | 8280 | 1.001 | 5769 | 0.697 |
| CodeLoad | 22858 | 412 | 0.018 | 4857 | 0.212 |
| Box2D | 5478 | 6081 | 1.110 | 3924 | 0.716 |
| zlib | 2288 | 2012 | 0.879 | 2396 | 1.047 |
| Typescript | 14378 | 25060 | 1.743 | 14452 | 1.005 |
| **Geomean ratio (17)** | | | **1.148** | | **1.053** |


Next: large typed-array boxed reads, then typed brand checks. Boxing/conversion belongs to runtime-perf.
No broader architectural change is justified by this lane’s evidence.
