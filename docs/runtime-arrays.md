# Runtime arrays lane

Session baseline 93c58ece (trunk conflict resolved; previous lane wins inherited).
Artifacts: target/runtime-loop-work/arrays-s6-*. Runtime and units primed untimed.
Fixed work on CPUs 20–29; exact perf stat instructions:u; profiles use instruction-period samples.

## Current changes

| Change | Before G | After G | Isolated effect |
| --- | ---: | ---: | ---: |
| Typed-first int32 reads; split reads remain Array-first | 244.481554 | 240.243458 | -1.734% |

Current isolated total: **244.481554→240.243458G (-1.734%)**.
All 20 fixed-work outputs match the baseline. No new guest allocations, copies, caches or roots.
Helper WAT fragments allocate temporary host Strings during unit generation; no retained metadata grows.
Rejected: direct small-GC-byte int32 loads save 8.49% in a micro but regress the matrix 0.18% / zlib 0.34%.
Rejected: typed-first dispatch for all split/int32 reads saves 1.82% overall but regresses Navier-Stokes 5.67%.

## Fixed-work matrix

| Workload | Baseline G | Current G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.954816 | 1.954814 | -0.000% |
| code-load | 5.771135 | 5.761763 | -0.162% |
| crypto | 1.099155 | 1.098949 | -0.019% |
| deltablue | 1.459266 | 1.459274 | +0.001% |
| earley-boyer | 1.216394 | 1.216413 | +0.002% |
| gbemu | 9.389414 | 9.385523 | -0.041% |
| mandreel | 53.027219 | 53.027134 | -0.000% |
| navier-stokes | 1.984542 | 1.965163 | -0.977% |
| pdfjs | 3.923830 | 3.923324 | -0.013% |
| raytrace | 1.488298 | 1.488291 | -0.000% |
| regexp | 4.413546 | 4.413566 | +0.000% |
| richards | 1.204140 | 1.204136 | -0.000% |
| splay | 4.789012 | 4.790142 | +0.024% |
| typescript | 18.445495 | 18.445340 | -0.001% |
| zlib | 132.873833 | 128.669712 | -3.164% |
| plb-binarytrees | 0.173800 | 0.173804 | +0.002% |
| plb-nbody | 0.414099 | 0.414101 | +0.000% |
| plb-spectral-norm | 0.375632 | 0.374835 | -0.212% |
| page | 0.451070 | 0.450325 | -0.165% |
| startup | 0.026856 | 0.026847 | -0.034% |

## Top 50 runtime helpers

Estimated self instructions and share of all guest samples. Clones included; scalar program bodies excluded.
Calls/instructions per call require instrumentation and are unavailable from these samples.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: | ---: |
| fs_get_numeric_index | 9.32% | 19,514,736,846 |
| fs_element_int32_index | 7.22% | 15,104,567,941 |
| fs_bit_or | 4.41% | 9,229,628,333 |
| fs_set_numeric_number | 3.94% | 8,253,153,218 |
| get_variable | 3.92% | 8,208,688,255 |
| get_property_or_array_value | 3.58% | 7,502,269,226 |
| fs_box_number | 3.43% | 7,177,568,157 |
| fs_set_numeric_index | 3.02% | 6,311,203,554 |
| fs_read_named_property_at | 2.93% | 6,129,125,759 |
| fs_local_fs_unboxed_fs_bit_or_6 | 2.03% | 4,240,740,199 |
| fs_element_split_index | 1.87% | 3,918,216,169 |
| add | 1.33% | 2,793,529,202 |
| cast_ref_to_i32_bool | 1.33% | 2,773,354,883 |
| set_property_value_at | 1.07% | 2,248,053,514 |
| fs_local_fs_unboxed_fs_bit_or_2 | 0.93% | 1,950,425,034 |
| fs_pair_add_rn_split | 0.81% | 1,704,733,736 |
| fs_call_scalar1_split | 0.79% | 1,647,482,333 |
| fs_bit_ushr | 0.78% | 1,631,074,688 |
| fs_local_fs_unboxed_sub_2 | 0.76% | 1,594,914,780 |
| fs_read_method_at | 0.74% | 1,545,749,706 |
| fs_local_fs_unboxed_fs_bit_shr_2 | 0.73% | 1,519,082,394 |
| fs_local_fs_unboxed_fs_bit_shr_6 | 0.72% | 1,500,431,744 |
| is_null_or_undefined | 0.65% | 1,369,943,259 |
| set_property_or_array_value | 0.60% | 1,259,179,914 |
| loose_equal | 0.59% | 1,235,682,062 |
| fs_property_split_at | 0.58% | 1,209,613,410 |
| fs_bit_shl | 0.58% | 1,208,287,100 |
| fs_lazy_value | 0.57% | 1,187,713,363 |
| fs_pair_add_ln_split | 0.55% | 1,149,659,888 |
| fs_local_fs_unboxed_fs_bit_and_2 | 0.55% | 1,149,190,296 |
| fs_local_fs_unboxed_fs_bit_and_9 | 0.51% | 1,069,907,436 |
| set_property_value_miss | 0.50% | 1,053,047,424 |
| fs_call_scalar0 | 0.49% | 1,018,485,722 |
| fs_string_write | 0.48% | 1,010,820,568 |
| fs_pair_add_ns_split | 0.47% | 982,479,673 |
| fs_pair_local_box | 0.44% | 915,761,021 |
| fs_local_fs_unboxed_fs_bit_shl_2 | 0.39% | 817,441,351 |
| fs_bitwise | 0.37% | 766,568,432 |
| fs_local_fs_unboxed_fs_bit_and_6 | 0.37% | 765,820,753 |
| fs_local_fs_unboxed_fs_bit_xor_1 | 0.35% | 735,259,080 |
| fs_read_named_property_miss | 0.34% | 712,369,971 |
| fs_pair_add_rr_split | 0.33% | 700,641,390 |
| ToPrimitive | 0.32% | 674,455,630 |
| fs_call_scalar1 | 0.32% | 662,640,252 |
| IsLessThan | 0.31% | 648,825,056 |
| fs_is_uint8array | 0.30% | 634,494,997 |
| fs_pair_add_lr_split | 0.28% | 585,568,109 |
| is_primitive | 0.28% | 581,255,705 |
| fs_call_scalar | 0.27% | 568,157,026 |
| ToNumeric | 0.27% | 565,926,812 |

## Correctness and remaining checks

New small int32 read regression passes default/unoptimized modules and threshold-2 encode-checked corpus.
Final broader focused regressions, independent-inf corpus, library checks, release/native equivalence,
page/private-memory/startup, Bowser preparation and timed Zoo measurements will be recorded before handoff.
No Test262 runs. No RSS win claimed. Remaining costs include type dispatch, Number boxing and shared/floating fallbacks.
Small-GC read fusion needs a guard that preserves large/integer-wide paths; current prototype is discarded.
