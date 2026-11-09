# Runtime arrays lane

Session baseline 93c58ece (trunk conflict resolved; previous lane wins inherited).
Artifacts: target/runtime-loop-work/arrays-s6-*. Runtime and units primed untimed.
Fixed work on CPUs 20–29; exact perf stat instructions:u; profiles use instruction-period samples.

## Current changes

| Change | Before G | After G | Isolated effect |
| --- | ---: | ---: | ---: |
| Typed-first int32 reads; split reads remain Array-first | 244.481554 | 240.243458 | -1.734% |
| Direct boxed Number stores into existing numeric Array cells | 240.243458 | 240.240092 | -0.001% |

Current isolated total: **244.481554→240.240092G (-1.735%)**.
All 20 fixed-work outputs match the baseline. No new guest allocations, copies, caches or roots.
Helper WAT fragments allocate temporary host Strings during unit generation; no retained metadata grows.
Rejected: direct small-GC-byte int32 loads save 8.49% in a micro but regress the matrix 0.18% / zlib 0.34%.
Rejected: typed-first dispatch for all split/int32 reads saves 1.82% overall but regresses Navier-Stokes 5.67%.

## Fixed-work matrix

| Workload | Baseline G | Current G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.954816 | 1.954178 | -0.033% |
| code-load | 5.771135 | 5.770897 | -0.004% |
| crypto | 1.099155 | 1.098950 | -0.019% |
| deltablue | 1.459266 | 1.459268 | +0.000% |
| earley-boyer | 1.216394 | 1.216392 | -0.000% |
| gbemu | 9.389414 | 9.385883 | -0.038% |
| mandreel | 53.027219 | 53.027149 | -0.000% |
| navier-stokes | 1.984542 | 1.956841 | -1.396% |
| pdfjs | 3.923830 | 3.923319 | -0.013% |
| raytrace | 1.488298 | 1.488286 | -0.001% |
| regexp | 4.413546 | 4.413559 | +0.000% |
| richards | 1.204140 | 1.202918 | -0.101% |
| splay | 4.789012 | 4.790144 | +0.024% |
| typescript | 18.445495 | 18.445344 | -0.001% |
| zlib | 132.873833 | 128.666226 | -3.167% |
| plb-binarytrees | 0.173800 | 0.173807 | +0.004% |
| plb-nbody | 0.414099 | 0.414109 | +0.002% |
| plb-spectral-norm | 0.375632 | 0.374835 | -0.212% |
| page | 0.451070 | 0.451142 | +0.016% |
| startup | 0.026856 | 0.026845 | -0.040% |

## Top 50 runtime helpers

Estimated self instructions and share of all guest samples. Clones included; scalar program bodies excluded.
Calls/instructions per call require instrumentation and are unavailable from these samples.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: | ---: |
| fs_element_int32_index | 8.34% | 17,436,202,997 |
| fs_get_numeric_index | 8.15% | 17,049,107,335 |
| get_variable | 4.70% | 9,820,500,363 |
| get_property_or_array_value | 4.06% | 8,487,520,557 |
| fs_box_number | 3.87% | 8,093,322,314 |
| fs_set_numeric_number | 3.28% | 6,867,371,285 |
| fs_set_numeric_index | 3.27% | 6,840,685,224 |
| fs_read_named_property_at | 3.09% | 6,463,717,778 |
| fs_bit_or | 2.49% | 5,213,623,066 |
| add | 2.15% | 4,494,255,430 |
| fs_local_fs_unboxed_fs_bit_or_6 | 2.11% | 4,415,299,129 |
| fs_element_split_index | 2.05% | 4,281,063,966 |
| set_property_value_at | 1.07% | 2,229,298,006 |
| cast_ref_to_i32_bool | 1.05% | 2,205,604,098 |
| fs_pair_add_rn_split | 0.94% | 1,958,946,650 |
| fs_lazy_value | 0.84% | 1,755,972,927 |
| fs_local_fs_unboxed_fs_bit_shr_2 | 0.83% | 1,725,534,978 |
| fs_read_method_at | 0.78% | 1,635,384,388 |
| fs_local_fs_unboxed_sub_2 | 0.72% | 1,497,555,224 |
| fs_property_split_at | 0.71% | 1,488,389,496 |
| fs_call_scalar1_split | 0.67% | 1,407,445,592 |
| fs_bit_ushr | 0.67% | 1,406,400,958 |
| set_property_or_array_value | 0.64% | 1,339,140,175 |
| fs_local_fs_unboxed_fs_bit_shr_6 | 0.63% | 1,312,332,180 |
| fs_local_fs_unboxed_fs_bit_or_2 | 0.62% | 1,298,699,728 |
| fs_local_fs_unboxed_fs_bit_and_2 | 0.58% | 1,206,800,457 |
| fs_local_fs_unboxed_fs_bit_and_6 | 0.57% | 1,196,528,243 |
| loose_equal | 0.49% | 1,032,380,286 |
| fs_string_write | 0.49% | 1,016,123,673 |
| is_null_or_undefined | 0.48% | 1,013,885,889 |
| fs_pair_add_ns_split | 0.46% | 951,663,281 |
| set_property_value_miss | 0.44% | 911,550,764 |
| fs_bit_shl | 0.43% | 902,324,133 |
| IsLessThan | 0.42% | 882,362,546 |
| ToPrimitive | 0.42% | 876,439,914 |
| fs_local_fs_unboxed_fs_bit_shl_2 | 0.40% | 845,872,632 |
| fs_pair_add_nr_split | 0.40% | 826,371,038 |
| fs_local_fs_unboxed_fs_bit_shl_6 | 0.39% | 812,685,322 |
| fs_call_scalar1 | 0.37% | 784,125,802 |
| fs_pair_add_rr_split | 0.35% | 733,989,911 |
| fs_call_scalar0 | 0.33% | 689,098,060 |
| fs_local_fs_unboxed_fs_bit_xor_1 | 0.30% | 627,338,247 |
| fs_lazy_box | 0.30% | 624,332,392 |
| fs_pair_local_box | 0.29% | 599,227,481 |
| fs_pair_add_ln_split | 0.27% | 569,980,482 |
| fs_typedarray_get_f64_fast | 0.26% | 545,262,390 |
| fs_bitwise | 0.25% | 528,202,373 |
| fs_read_named_property_miss | 0.25% | 518,370,286 |
| fs_is_uint8array | 0.23% | 481,988,062 |
| fs_bit_and | 0.21% | 436,170,992 |

## Correctness and remaining checks

New small int32 read regression passes default/unoptimized modules and threshold-2 encode-checked corpus.
Final broader focused regressions, independent-inf corpus, library checks, release/native equivalence,
page/private-memory/startup, Bowser preparation and timed Zoo measurements will be recorded before handoff.
No Test262 runs. No RSS win claimed. Remaining costs include type dispatch, Number boxing and shared/floating fallbacks.
Small-GC read fusion needs a guard that preserves large/integer-wide paths; current prototype is discarded.
