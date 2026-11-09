# Numeric runtime performance

Source baseline: `011a1204`. Retained changes: bitwise zero masks use IEEE magnitude bits; truthiness dispatch separates undefined and non-null immediates. Number truthiness also compares unsigned magnitudes directly. All general coercion/kind fallbacks remain.

## Iteration tooling and dispatch evidence

Diagnostic truthiness bins add four fixed i64 counters (32 B) to instrumented modules only. No guest allocation, copy or host crossing per entry; ordinary caches and benchmark artifacts remain uninstrumented.
Known-count fixture passes exactly: 4,000 Numbers (3,000 falsy), 3,000 immediates and 1,000 undefined values after subtracting initialization.
Across 19/20 workloads: 86,450,063 truthiness calls; 45,734,314 immediates (52.9%), 37,171,407 Numbers (43.0%, including 14,237,144 falsy), 513,695 undefined, 3,030,647 other heap values. Number-first dispatch would penalize the larger group.
The fast-loop wrapper now fingerprints compiler/runtime/example sources before queueing and after building, rejecting edits during either interval. `bash -n` passes.
The first zero-mask comparison was invalid: both builds contain identical guest code because a source edit raced the control build. These receipts are retained as identical-code noise controls, not evidence of a win. The untouched `numbers10-control` runtime matches the prior baseline Wasm/native hashes exactly; only this control is used below.

## Current top 50 runtime helpers

Fresh zero-mask trial profile with untimed runtime/unit preparation, CPUs 20–29, two exact process-counter repetitions. Self instructions are sampling estimates. Calls come from separate instrumented execution; diagnostic spectral-norm lacks SharedArrayBuffer, so entries cover 19/20 workloads and are lower bounds. Instructions/entry are upper estimates; inlining affects attribution.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 9.74% | 18,430,151,249 | >=0 | N/A |
| fs_get_numeric_index | 5.62% | 10,628,255,457 | >=74,538,961 | <=142.6 |
| fs_bit_or | 3.18% | 6,024,043,586 | >=75,327,181 | <=80.0 |
| add | 3.11% | 5,874,329,310 | >=65,260,888 | <=90.0 |
| fs_set_numeric_number | 3.04% | 5,748,750,405 | >=71,373,746 | <=80.5 |
| fs_typedarray_get_f64_fast | 3.03% | 5,727,472,944 | >=82,296,176 | <=69.6 |
| fs_element_split_index | 3.01% | 5,684,933,144 | >=37,331,800 | <=152.3 |
| fs_typedarray_set_f64_fast | 2.93% | 5,533,517,084 | >=80,619,234 | <=68.6 |
| get_property_or_array_value | 2.62% | 4,950,431,901 | >=44,473,722 | <=111.3 |
| fs_set_numeric_index | 2.46% | 4,656,151,985 | >=53,018,849 | <=87.8 |
| fs_box_number | 2.04% | 3,850,018,717 | >=302,620,648 | <=12.7 |
| cast_ref_to_i32_bool | 1.36% | 2,575,638,759 | >=86,450,063 | <=29.8 |
| fs_pair_add_rn_split | 0.92% | 1,749,330,229 | >=44,238,883 | <=39.5 |
| fs_read_method_at | 0.82% | 1,548,883,291 | >=16,802,242 | <=92.2 |
| fs_set_property_add_at | 0.70% | 1,315,192,390 | >=4,835,116 | <=272.0 |
| fs_string_write | 0.60% | 1,135,609,471 | >=2,895,471 | <=392.2 |
| set_property_or_array_value | 0.59% | 1,124,449,859 | >=11,528,963 | <=97.5 |
| fs_call_scalar0 | 0.59% | 1,106,820,850 | >=7,128,443 | <=155.3 |
| fs_pair_add_ln_split | 0.57% | 1,080,973,732 | >=14,994,211 | <=72.1 |
| fs_property_split_at | 0.56% | 1,061,436,569 | >=14,334,660 | <=74.0 |
| loose_equal | 0.52% | 975,042,434 | >=16,154,312 | <=60.4 |
| fs_bit_ushr | 0.50% | 944,409,572 | >=13,325,058 | <=70.9 |
| fs_bit_shl | 0.47% | 894,417,363 | >=14,426,851 | <=62.0 |
| fs_unit_read_at | 0.46% | 877,194,491 | >=51,903,267 | <=16.9 |
| fs_pair_add_ns_split | 0.42% | 795,261,554 | >=13,779,647 | <=57.7 |
| fs_read_named_property_miss | 0.41% | 783,959,085 | >=6,627,126 | <=118.3 |
| fs_read_named_property_at | 0.41% | 769,096,333 | >=22,751,981 | <=33.8 |
| fs_bit_and | 0.32% | 612,658,771 | >=8,577,725 | <=71.4 |
| fs_lazy_box | 0.32% | 600,093,066 | >=17,760,130 | <=33.8 |
| fs_call_scalar1 | 0.32% | 598,013,064 | >=5,391,000 | <=110.9 |
| fs_call_scalar3 | 0.29% | 545,890,745 | >=1,365,859 | <=399.7 |
| ToPrimitive | 0.27% | 515,114,515 | >=7,412,930 | <=69.5 |
| fs_call_scalar2 | 0.26% | 490,794,127 | >=3,267,688 | <=150.2 |
| fs_pair_local_box | 0.25% | 476,141,360 | >=12,513,475 | <=38.1 |
| ToNumber | 0.24% | 461,066,579 | >=7,725,038 | <=59.7 |
| ToNumeric | 0.24% | 456,447,382 | >=12,208,345 | <=37.4 |
| fs_get_property_value_walk | 0.23% | 436,025,001 | >=1,167,537 | <=373.5 |
| sub | 0.22% | 422,038,529 | >=5,080,452 | <=83.1 |
| fs_pair_add_rr_split | 0.22% | 420,865,203 | >=14,548,790 | <=28.9 |
| fs_bitwise | 0.22% | 415,157,455 | >=3,786,053 | <=109.7 |
| fs_lazy_value | 0.22% | 409,271,068 | >=18,910,293 | <=21.6 |
| less_than | 0.22% | 408,457,908 | >=6,883,679 | <=59.3 |
| fs_call_scalar | 0.20% | 382,272,315 | >=19,415,931 | <=19.7 |
| fs_pair_greater_than_or_equal_ee_value | 0.20% | 371,785,458 | >=4,373,946 | <=85.0 |
| fs_read_other_shape_at | 0.19% | 358,760,206 | >=7,453,647 | <=48.1 |
| fs_pair_add_nr_split | 0.18% | 347,518,910 | >=12,738,732 | <=27.3 |
| fs_pair_less_than_ee_value | 0.17% | 330,109,793 | >=3,512,924 | <=94.0 |
| fs_local_string_method_at | 0.17% | 319,132,247 | >=3,844,858 | <=83.0 |
| fs_string_concat | 0.17% | 314,763,766 | >=1,612,503 | <=195.2 |
| strict_equal | 0.17% | 312,376,655 | >=4,980,556 | <=62.7 |

## Running decisions

| Trial | Evidence | Decision |
| --- | --- | --- |
| Truthiness operand bins | known-count fixture and 19 workload outputs pass | diagnostic only |
| Integer zero masks in OR/unsigned shift | matrix 221.740368 -> 221.628177G (-0.0506%); zlib -0.0972% | retained |
| Direct truthiness immediate/null branches | matrix 221.628177 -> 221.188309G (-0.1985%); native text -32 KiB | retained |
| Unsigned Number truthiness comparison | matrix 221.188309 -> 221.148198G (-0.0181%); one instruction/Number saved | retained; +4 KiB native text |
| Prior addition identity/equality dispatch trials | no reproducible aggregate benefit | removed in prior session |

No Test262 run. Shared Number boxes remain immutable; no cache ABI or unit format change. Preparation RSS/fault and QuickJS gaps remain open. Scratch receipts: `target/runtime-loop-work/numbers10-*`.

The zero-mask drivers save 1 instruction for OR with zero, 3 with nonzero masks; unsigned shift saves 3 with zero, 5 with nonzero counts. Three repetitions, initialization-subtracted, identical outputs. OR wrapper fallback is unchanged; unsigned-shift wrapper saves about 2 instructions.
Both compiler modes pass `runtime-bitwise-zero`, including signed zeros, NaN payloads, subnormals, infinities, wide integers and ordered object coercion. A six-variant tier-0 selection passes. Final encode-checked threshold-2 corpus with both retained changes: eight variants, 42 interpreter entries, 22 compilations, no failures.
Native OR body stays 992 B; unsigned-shift body 1,448 -> 1,416 B. Whole runtime text stays 8,597,504 B; runtime Wasm 1,575,184 -> 1,575,188 B. No new allocations, retained roots, caches, capacity, conversions or copies. No resident-memory improvement claimed. Page/startup repetitions and final release checks remain pending.

Truthiness drivers save 4 instructions for Numbers/strings/objects, 6 for booleans/null, and 8 for undefined (three initialization-subtracted repetitions). Four whole-module variants pass for general truthiness/Number edge cases. The direct tiered CLI regression passes with encoding verification.
Truthiness native body 680 -> 664 B; runtime text 8,597,504 -> 8,564,736 B, serialized image 12,286,032 -> 12,249,168 B, Wasm size unchanged. Combined matrix vs untouched control: -0.2490%. Seven-run zero-mask repetition: zlib -116.6M instructions, Richards -0.43M, page +0.17%, startup +0.0014% (effectively unchanged). Final release checks remain pending.

Unsigned comparison moves the sign bias onto the constant limit. The helper shrinks 664 -> 656 native bytes, while full text grows 4 KiB to 8,568,832 B (still 28 KiB below control). Wasm grows 4 B. Combined isolated matrix improvement: 0.2671%. All four truthiness whole-module variants, four direct tiered/encode-checked scripts, and the eight-variant threshold-2 corpus pass. Final release/source refresh remains pending; the earlier two-change release and its 20 unit Wasm / 38 unit native sections match the fast-loop artifacts byte for byte.
Full library suite before the unsigned comparison: 474 pass, 22 ignored. Supplied-main comparison for that release: 246.031773 -> 218.382652G instructions (-11.238%); includes integrator merges/other lanes. The six setup-subtracted Zoo kernels improve 0.884–18.904% vs supplied main.
