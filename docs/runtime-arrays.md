# Runtime arrays lane

Session baseline: merge 56b3d9e6. Artifacts: target/runtime-loop-work/arrays-s7-* and target/arrays-s7-*.
Runtime-loop host profile; runtime/units primed untimed. Instructions:u, CPUs 20–29; no wall-time claim.

## Accepted changes

| Change | Before G | After G | Isolated effect |
| --- | ---: | ---: | ---: |
| 73a44634: kind-first GC storage dispatch | 238.576948 | 238.411141 | -0.069% |
| 7cdff362: fixed attached-buffer view length | 238.411141 | 238.396053 | -0.006% |
| Boxed Array hole cast branches | 238.396053 | 238.374228 | -0.009% |

Byte and 32-bit views skip irrelevant backing-type tests; mismatched/reinterpreted storage keeps the general fallback.
No added allocations, copies, caches, roots or object fields. Kind dispatch keeps core Wasm/native text sizes unchanged; length shortcut adds 22 Wasm B, hole checks add another 48 Wasm B before the two formatting nops; native text remains 8,593,408 B.
Read micros (200k operations, three reps): small byte -2.07–2.18%; Int32 -1.04–1.11%.
Boxed cell read/write micros (600k): -0.70–0.88% for object, boolean and undefined values.
Boxed store micros (600k): small byte -1.42%; Int32 -0.72%. Array, Float64 and large-linear read controls flat.
All 20 matrix outputs match. Small-GC improvements mainly benefit Gameboy/PdfJS; zlib remains dominated by fused linear accesses.

## Fixed-work matrix

| Workload | Before G | After G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.954044 | 1.954048 | +0.000% |
| code-load | 5.757238 | 5.767640 | +0.181% |
| crypto | 1.097973 | 1.098037 | +0.006% |
| deltablue | 1.459330 | 1.459327 | -0.000% |
| earley-boyer | 1.229829 | 1.229820 | -0.001% |
| gbemu | 9.264227 | 9.115907 | -1.601% |
| mandreel | 52.939147 | 52.939137 | -0.000% |
| navier-stokes | 1.956902 | 1.956901 | -0.000% |
| pdfjs | 3.911275 | 3.881886 | -0.751% |
| raytrace | 1.486485 | 1.486483 | -0.000% |
| regexp | 4.416924 | 4.416930 | +0.000% |
| richards | 1.200452 | 1.200448 | -0.000% |
| splay | 5.027945 | 5.026751 | -0.024% |
| typescript | 18.509454 | 18.509479 | +0.000% |
| zlib | 126.931363 | 126.928149 | -0.003% |
| plb-binarytrees | 0.173696 | 0.173705 | +0.005% |
| plb-nbody | 0.413650 | 0.413648 | -0.001% |
| plb-spectral-norm | 0.374850 | 0.374849 | -0.000% |
| page | 0.445284 | 0.451143 | +1.316% |
| startup | 0.026879 | 0.026854 | -0.092% |

Seven-rep source-identical repeats: page +0.17%, CodeLoad +0.18%, startup -0.04%.
Initial page +1.32% did not repeat; tiered host/unit preparation makes these process totals variable.

## Top 50 runtime helpers

Sampled self instructions/share of guest samples; generated clones included, program bodies excluded.
Entry counts are not yet collected for this build; instructions/call unavailable.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_get_numeric_index | 10.30% | 21,308,655,618 |
| fs_element_int32_index | 7.65% | 15,818,341,755 |
| get_variable | 4.10% | 8,476,494,079 |
| get_property_or_array_value | 3.39% | 7,021,821,950 |
| fs_bit_or | 3.38% | 6,982,103,023 |
| fs_read_named_property_at | 3.33% | 6,892,066,771 |
| fs_set_numeric_index | 3.27% | 6,761,511,854 |
| fs_box_number | 3.19% | 6,601,078,821 |
| fs_set_numeric_number | 2.99% | 6,183,726,892 |
| fs_local_fs_unboxed_fs_bit_or_6 | 2.13% | 4,402,003,457 |
| fs_element_split_index | 1.77% | 3,660,332,940 |
| add | 1.42% | 2,944,506,958 |
| set_property_value_at | 1.15% | 2,371,621,096 |
| cast_ref_to_i32_bool | 1.06% | 2,188,380,587 |
| fs_local_fs_unboxed_fs_bit_or_2 | 0.98% | 2,026,876,603 |
| fs_read_method_at | 0.86% | 1,783,667,173 |
| fs_local_fs_unboxed_fs_bit_shr_2 | 0.79% | 1,632,026,199 |
| fs_pair_add_rn_split | 0.74% | 1,527,215,989 |
| fs_call_scalar1_split | 0.71% | 1,459,701,830 |
| fs_pair_add_ns_split | 0.69% | 1,423,690,029 |
| fs_property_split_at | 0.64% | 1,333,481,009 |
| fs_lazy_value | 0.64% | 1,321,411,345 |
| fs_local_fs_unboxed_sub_2 | 0.60% | 1,247,448,616 |
| set_property_or_array_value | 0.57% | 1,175,980,423 |
| fs_local_fs_unboxed_fs_bit_shr_6 | 0.56% | 1,161,363,928 |
| fs_bit_shl | 0.55% | 1,140,932,726 |
| fs_is_uint8array | 0.53% | 1,096,383,776 |
| fs_string_write | 0.48% | 993,313,665 |
| is_null_or_undefined | 0.47% | 981,745,381 |
| fs_local_fs_unboxed_fs_bit_and_6 | 0.47% | 972,797,573 |
| fs_pair_add_ln_split | 0.46% | 954,001,199 |
| loose_equal | 0.46% | 946,548,024 |
| fs_local_fs_unboxed_fs_bit_xor_1 | 0.44% | 900,431,505 |
| set_property_value_miss | 0.40% | 836,419,941 |
| fs_local_fs_unboxed_fs_bit_and_2 | 0.40% | 821,711,940 |
| fs_bit_ushr | 0.39% | 806,021,369 |
| fs_call_scalar1 | 0.37% | 764,841,393 |
| fs_pair_local_box | 0.37% | 764,396,145 |
| fs_local_fs_unboxed_fs_bit_and_9 | 0.37% | 755,621,783 |
| fs_bitwise | 0.36% | 753,059,193 |
| fs_read_named_property_miss | 0.36% | 743,040,785 |
| fs_call_scalar0 | 0.35% | 718,241,368 |
| ToNumeric | 0.34% | 709,498,163 |
| ToNumber | 0.32% | 659,449,746 |
| fs_local_fs_unboxed_fs_bit_shl_2 | 0.32% | 658,335,329 |
| is_primitive | 0.29% | 605,138,087 |
| fs_typedarray_get_f64_fast | 0.29% | 601,260,775 |
| fs_local_fs_unboxed_fs_bit_shl_6 | 0.28% | 588,265,654 |
| fs_get_property_value_walk | 0.28% | 585,606,866 |
| fs_pair_add_rr_split | 0.27% | 564,888,180 |

## Validation and remaining work

16 focused default/unoptimized module variants pass, including cross-type storage aliasing.
Fresh-cache encode-checked threshold-2 corpus: 14 variants, 85 interpreter entries, 35 compilations, zero failures.
Initial misplaced unit filter selected unrelated ignored probes (nine missing-input failures); exact focused rerun passes.
Storage-dispatch library suite: 473 passed, 22 ignored. No Test262 runner invoked.
Length shortcut: eight focused default/unoptimized module variants and eight fresh-cache encode-checked threshold-2 variants pass.
Fixed-buffer length micros: -0.63–0.74%; resizable controls +0.07–0.08%. Detached and shared fallbacks unchanged.
All 20 length-shortcut matrix outputs match; Gameboy -0.074%, aggregate -0.006% (too small for a broad speed claim).
Rejected unboxed typed-first stores: aggregate -0.281%, but Navier +2.88%, Crypto +1.45%, ordinary Array micro +1.05–1.27%.
Hole check: eight default/unoptimized module variants pass. Legacy whole-module EH formatting needs a nop separator; the initial trial failed compilation and the corrected form passes.
Remaining: release build/matrix; page/private memory and preparation probes; refreshed Zoo scores.
Previous session: int32 dispatch and boxed numeric Array stores reduced fixed-work instructions 1.735%.
Last complete release/QuickJS comparison: Gameboy 1.01x, zlib 0.82x, CodeLoad 0.02x; timing is noisy on the shared host.
No RSS improvement is inferred from reduced dynamic instruction traffic.
