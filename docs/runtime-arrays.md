# Runtime arrays lane

Session baseline 5ba63d1a. CLI SHA 0fdfc6034c1d; frozen main CLI 7093ff1356d68339.
Ready runtimes and units, fixed work, CPUs 20–29, perf stat instructions:u. Scratch: target/.

## Changes

| Commit / change | Before G | After G | Isolated change | Native helper bytes |
| --- | ---: | ---: | ---: | ---: |
| 2fa26f03 inline indexed ToInt32 | 252.406025 | 252.115103 | -0.115% | 1,536→1,936 |
| 482eed28 common boxed receivers first | 252.115103 | 250.228927 | -0.748% | 3,120→3,128 |
| 61b8fc0c combine integer kind checks | 250.228927 | 249.185453 | -0.417% | 1,936→1,896 |

Lane-only **-1.276%**. Release vs frozen main: 265.814629→247.346895G (**-6.948%**, includes inherited changes).
Three-rep micros: indexed Array coercion -3.65%; combined guards: typed integer reads -2.35%,
Array integer reads +0.44% (still -3.22% from baseline). Boxed typed reads -1.05%; boxed Arrays -1.18%;
aliased strict arguments +5.03% from two additional brand checks. General fallbacks remain.

## Fixed-work matrix

Matching runtime-loop host profiles isolate this lane; release column is this worktree’s build.

| Workload | Before loop G | Final loop G | Change | Final release G |
| --- | ---: | ---: | ---: | ---: |
| box2d | 1.927761 | 1.923666 | -0.212% | 1.913983 |
| code-load | 5.754981 | 5.754866 | -0.002% | 5.311273 |
| crypto | 1.103259 | 1.102715 | -0.049% | 1.099782 |
| deltablue | 1.455702 | 1.455624 | -0.005% | 1.453412 |
| earley-boyer | 1.153391 | 1.152259 | -0.098% | 1.143942 |
| gbemu | 9.465476 | 9.412437 | -0.560% | 9.384206 |
| mandreel | 58.211664 | 57.058883 | -1.980% | 56.872865 |
| navier-stokes | 1.983498 | 1.980367 | -0.158% | 1.978468 |
| pdfjs | 3.860644 | 3.840495 | -0.522% | 3.643406 |
| raytrace | 1.502933 | 1.502137 | -0.053% | 1.499723 |
| regexp | 4.425154 | 4.414841 | -0.233% | 4.408925 |
| richards | 1.202724 | 1.202717 | -0.001% | 1.200855 |
| splay | 4.009895 | 4.009884 | -0.000% | 4.008163 |
| typescript | 17.578180 | 17.571526 | -0.038% | 17.483652 |
| zlib | 137.337941 | 135.377924 | -1.427% | 134.618388 |
| plb-binarytrees | 0.172988 | 0.172977 | -0.006% | 0.172117 |
| plb-nbody | 0.413880 | 0.411328 | -0.617% | 0.410480 |
| plb-spectral-norm | 0.375555 | 0.375554 | -0.000% | 0.374439 |
| page | 0.443656 | 0.438537 | -1.154% | 0.342754 |
| startup | 0.026742 | 0.026717 | -0.093% | 0.026062 |

Page counts alternate between ~438/443M on both loop builds; do not interpret small page deltas as stable.

## Top 50 runtime helpers

Self instruction estimates; calls and instructions/call N/A. Inlined work moves attribution between helpers.
Artifacts: target/runtime-loop-work/arrays-s4-release/.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_element_int32_index | 9.02% | 19,825,810,628 |
| fs_get_numeric_index | 6.83% | 15,014,107,905 |
| get_variable | 4.71% | 10,361,624,545 |
| get_property_or_array_value | 3.96% | 8,696,117,237 |
| fs_box_number | 3.59% | 7,892,538,679 |
| fs_bit_or | 3.09% | 6,799,319,955 |
| fs_read_named_property_at | 2.98% | 6,547,561,765 |
| fs_typedarray_set_f64_fast | 2.98% | 6,547,262,838 |
| fs_set_numeric_number | 2.54% | 5,578,369,223 |
| fs_set_numeric_index | 2.49% | 5,483,868,697 |
| add | 1.99% | 4,375,282,143 |
| fs_element_split_index | 1.89% | 4,163,238,096 |
| fs_typedarray_get_f64_fast | 1.17% | 2,568,392,974 |
| fs_pair_add_rn_split | 1.13% | 2,480,170,425 |
| fs_lazy_value | 1.04% | 2,287,758,267 |
| set_property_value_at | 1.03% | 2,264,397,443 |
| cast_ref_to_i32_bool | 0.95% | 2,079,984,726 |
| set_property_or_array_value | 0.64% | 1,408,776,892 |
| fs_bit_shl | 0.63% | 1,395,348,339 |
| fs_property_split_at | 0.63% | 1,391,091,707 |
| fs_read_method_at | 0.62% | 1,361,784,901 |
| fs_call_scalar1_split | 0.53% | 1,155,877,851 |
| fs_bit_ushr | 0.51% | 1,130,470,751 |
| fs_string_write | 0.51% | 1,127,505,188 |
| fs_pair_add_lr_split | 0.45% | 985,515,349 |
| fs_is_uint8array | 0.43% | 950,052,128 |
| IsLessThan | 0.42% | 920,357,912 |
| fs_pair_add_ln_split | 0.41% | 909,160,492 |
| is_null_or_undefined | 0.40% | 883,383,016 |
| set_property_value_miss | 0.40% | 881,671,201 |
| fs_pair_add_ns_split | 0.38% | 828,171,421 |
| fs_pair_local_box | 0.36% | 794,962,900 |
| fs_pair_add_rr_split | 0.36% | 790,913,112 |
| fs_read_named_property_miss | 0.35% | 762,193,096 |
| loose_equal | 0.33% | 720,707,046 |
| fs_call_scalar0 | 0.32% | 712,133,288 |
| fs_lazy_box | 0.32% | 708,704,604 |
| fs_call_scalar1 | 0.28% | 614,870,155 |
| fs_call_scalar3 | 0.26% | 574,778,036 |
| fs_bitwise | 0.26% | 567,792,908 |
| ToPrimitive | 0.26% | 567,204,953 |
| fs_pair_add_nr_split | 0.25% | 560,352,597 |
| fs_bit_and | 0.25% | 551,526,831 |
| fs_call_scalar | 0.23% | 506,518,218 |
| fs_compact_append | 0.21% | 471,199,873 |
| ToNumber | 0.20% | 442,310,752 |
| sub | 0.19% | 419,762,712 |
| ToNumeric | 0.19% | 414,406,270 |
| fs_regex_write_units | 0.18% | 386,431,740 |
| propertymap_get | 0.17% | 375,824,249 |

## Correctness and memory

Library: **467 passed, 22 ignored**. Focused whole modules: six default/unoptimized executions pass.
Encode-checked threshold-2 and independent-inf corpora: **10 cases each, zero failures**.
An initial misplaced Rust filter started unrelated ignored diagnostics; stopped and corrected.
Its Test262 source audit failed on a missing fixture; no Test262 suite or conformance cases ran.
All nine distributed runtime and 44 private-cache native objects match runtime-loop code.
Core .text 8,577,024; cwasm 12,258,416 bytes unchanged; Wasm +4 bytes. Final int32 unit helper +360 bytes.
No new guest allocations, payload copies, caches, roots, backing layouts or retention.
Cold-unit release page, 3 reps vs main: 1.149623→1.153698G instructions (+0.354%); faults 11,210→11,316;
minimum peak 62.965→63.164 MiB; median private dirty 40.855→40.918 MiB. No memory win.
Cold-unit startup: 101.079→101.374M instructions; faults 2,833→2,851; peak 39.008→39.871 MiB.
Warm direct-CLI startup instructions 26.070→26.062M; spawnrss faults 1,127→1,117. Seven-rep HWM: 14.42→18.95 MiB.
Warm HWM gap remains unresolved: sampled live release RSS ~14.5 MiB; isolated loop before/after
is flat (15.50→15.48 MiB minimum). Do not attribute the release-vs-main peak gap to reduced allocations.
Bowser preparation, 3 reps: base 0.933140→0.933238G; TypeScript 1.351456→1.351126G; faults 9,274→9,202
and 14,962→14,891. Runtime primed untimed per binary/config. Earlier warm-native page counts discarded.

## Timed Zoo and QuickJS

CPU-14/15 timing locks remained occupied through the session. The unstarted targeted Zoo and
head-to-head waits were cancelled; no fresh wall-time score is claimed. The full instruction matrix
above covers all 15 Zoo drivers; the timed refresh remains for the next quiet slot.

## Rejected and next

Generic struct narrowing: zlib +2.03%, typed micro +3.86%, Array micro +6.39%; discarded.
Shared conversion tail: 1,936→1,608 bytes, but zlib 137.047→137.337G; discarded.
Result-typed structured blocks also expose an encoder signature omission; void workaround passed, then discarded.
Wasmtime translate_ref_test still tests the i31 tag on a known struct; native evidence in target/arrays-s4-int32-struct.asm.
Next: fuse large boxed typed stores. Boxed stores (2.49% guest) still call fs_typedarray_set_f64_fast (2.98%)
after Object/view/kind/Number checks; measure the repeated work and small-view tradeoff before keeping it.
