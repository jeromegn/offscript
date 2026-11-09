# Numeric runtime performance

Session source `011a1204`; supplied main CLI SHA `3b5e5455b04111f5` (probe `7f7a0309`). No merges, pushes or Test262 runs.
**Isolated matrix: 221.740368 -> 221.148198G instructions (-0.2671%).** Three retained helper optimizations; all general fallbacks and primitive immutability preserved.
Runtime native text 8,597,504 -> 8,568,832 B (-28 KiB); cwasm -32 KiB, Wasm +8 B. No measured resident-memory win.

| Commit | Change | Isolated effect |
| --- | --- | --- |
| ef93eaa3 | IEEE zero masks in OR/unsigned shift | -0.0506%; 1–5 instructions/numeric operation |
| 5c9f64fb | separate undefined and non-null immediates in truthiness | -0.1985%; 4–8 instructions/check; text -32 KiB |
| c39588f3 | move sign bias onto the Number truthiness limit | -0.0181%; 1 instruction/Number; text +4 KiB |

OR native body stays 992 B; unsigned shift 1,448 -> 1,416 B; truthiness 680 -> 656 B. The last comparison shrinks its helper 8 B but surrounding native layout grows 4 KiB; this cost is included above.
No new guest allocations, copies, conversions, roots, queues, caches, retained capacity or host crossings. No unit format/ABI change. Compiler rewrites allocate fixed small instruction vectors once per owned helper and skip frozen definitions.

## Measurement and correctness

20 fixed workloads: 15 Zoo scripts / 17 scores, three PLB kernels, page and startup. Ready runtimes and primed units; perf instructions:u on CPUs 20–29. Process deltas use matching host profiles. Self instructions below are sampling estimates.
Final fast-loop/release runtime Wasm/native text, all 20 initial-unit Wasm files and 38 unit native text sections match byte for byte. Builds use agent-cargo through runtime-loop; final CLI/probe are this worktree’s release builds.

474 library tests pass, 22 ignored. Six focused whole-module variants pass across both compiler modes; four direct tiered scripts pass with encoding verification. Final threshold-2 corpus: eight variants, 42 entries, 22 compilations; independent inf corpus: eight variants, 2,102 entries, zero compilations; no failures.

Tooling commits 2bd37564/2a4245b1 add truthiness kind counters, reject source edits during queued/active builds, and preserve the baseline SHA in all receipts. Known-count fixture passes: 4,000 Numbers (3,000 falsy), 3,000 immediates, 1,000 undefined. Four diagnostic-only i64 bins add 32 B; normal caches/code remain uninstrumented.
Truthiness mix: 52.9% immediates, 43.0% Numbers. Keep immediate dispatch first. The first comparison raced a control build and emitted identical guest code; those receipts are discarded as optimization evidence. The rebuilt control matches the prior baseline runtime hashes.
Final scripts/agents.py check passes. Scratch receipts/profiles/micros: target/runtime-loop-work/numbers10-*.

## Current top 50 runtime helpers

Calls are from a separate matching instrumented artifact. Diagnostic spectral norm lacks SharedArrayBuffer, so counts cover 19/20 workloads and are lower bounds; the normal CLI passes. Dynamic-unit-local entries are omitted; instructions/call are upper estimates and include inlining attribution effects.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 10.38% | 19,576,638,377 | >=0 | N/A |
| fs_get_numeric_index | 5.29% | 9,967,547,451 | >=74,538,964 | <=133.7 |
| fs_typedarray_set_f64_fast | 3.24% | 6,115,183,267 | >=80,619,234 | <=75.9 |
| fs_bit_or | 3.19% | 6,014,815,157 | >=75,327,181 | <=79.8 |
| add | 3.12% | 5,885,766,153 | >=65,260,888 | <=90.2 |
| fs_typedarray_get_f64_fast | 3.01% | 5,678,918,596 | >=82,296,176 | <=69.0 |
| get_property_or_array_value | 2.84% | 5,356,906,155 | >=44,473,726 | <=120.5 |
| fs_set_numeric_number | 2.78% | 5,251,194,352 | >=71,374,082 | <=73.6 |
| fs_set_numeric_index | 2.77% | 5,230,268,526 | >=53,018,850 | <=98.6 |
| fs_element_split_index | 2.03% | 3,837,117,405 | >=37,331,816 | <=102.8 |
| fs_box_number | 1.71% | 3,233,005,174 | >=302,621,675 | <=10.7 |
| cast_ref_to_i32_bool | 1.11% | 2,100,311,467 | >=86,450,093 | <=24.3 |
| fs_pair_add_rn_split | 0.86% | 1,619,479,581 | >=44,238,883 | <=36.6 |
| fs_read_method_at | 0.84% | 1,580,932,918 | >=16,802,246 | <=94.1 |
| set_property_or_array_value | 0.68% | 1,287,621,892 | >=11,528,965 | <=111.7 |
| fs_set_property_add_at | 0.67% | 1,272,306,814 | >=4,835,116 | <=263.1 |
| fs_bit_shl | 0.67% | 1,266,506,324 | >=14,426,851 | <=87.8 |
| fs_string_write | 0.58% | 1,100,130,125 | >=2,895,472 | <=379.9 |
| fs_property_split_at | 0.50% | 944,134,976 | >=14,334,690 | <=65.9 |
| fs_call_scalar0 | 0.50% | 940,306,553 | >=7,128,443 | <=131.9 |
| fs_bit_ushr | 0.49% | 925,089,309 | >=13,325,058 | <=69.4 |
| fs_unit_read_at | 0.49% | 918,152,233 | >=51,903,289 | <=17.7 |
| loose_equal | 0.46% | 858,543,527 | >=16,154,312 | <=53.1 |
| fs_pair_add_ln_split | 0.40% | 763,418,421 | >=14,994,211 | <=50.9 |
| fs_pair_add_ns_split | 0.39% | 743,233,639 | >=13,779,647 | <=53.9 |
| fs_read_named_property_at | 0.37% | 689,744,189 | >=22,751,981 | <=30.3 |
| fs_read_named_property_miss | 0.36% | 676,254,526 | >=6,627,126 | <=102.0 |
| ToPrimitive | 0.36% | 671,363,742 | >=7,412,930 | <=90.6 |
| fs_lazy_box | 0.33% | 614,397,518 | >=17,760,134 | <=34.6 |
| fs_lazy_value | 0.30% | 566,732,931 | >=18,910,297 | <=30.0 |
| fs_call_scalar1 | 0.29% | 545,389,505 | >=5,391,000 | <=101.2 |
| fs_pair_local_box | 0.28% | 526,573,971 | >=12,513,475 | <=42.1 |
| fs_bit_and | 0.27% | 500,634,905 | >=8,577,725 | <=58.4 |
| fs_pair_add_nr_split | 0.26% | 483,205,822 | >=12,738,732 | <=37.9 |
| ToNumeric | 0.23% | 434,752,097 | >=12,208,989 | <=35.6 |
| fs_pair_add_lr_split | 0.23% | 434,472,521 | >=10,044,758 | <=43.3 |
| fs_pair_add_rr_split | 0.22% | 420,790,706 | >=14,548,790 | <=28.9 |
| fs_get_property_value_walk | 0.22% | 418,875,619 | >=1,167,537 | <=358.8 |
| fs_call_scalar3 | 0.22% | 409,392,045 | >=1,365,859 | <=299.7 |
| fs_read_other_shape_at | 0.21% | 387,666,698 | >=7,453,647 | <=52.0 |
| fs_call_scalar2 | 0.20% | 384,916,129 | >=3,267,688 | <=117.8 |
| less_than | 0.19% | 360,896,072 | >=6,883,679 | <=52.4 |
| sub | 0.19% | 355,104,055 | >=5,080,452 | <=69.9 |
| fs_call_scalar | 0.18% | 335,244,663 | >=19,415,931 | <=17.3 |
| fs_intrinsic_charCodeAt_1_f64 | 0.18% | 330,277,634 | >=1,408,107 | <=234.6 |
| strict_equal | 0.17% | 321,631,076 | >=4,980,556 | <=64.6 |
| fs_bitwise | 0.16% | 311,073,579 | >=3,786,053 | <=82.2 |
| fs_unit_store_at | 0.16% | 310,333,471 | >=17,618,998 | <=17.6 |
| fs_scalar_fallback | 0.16% | 301,927,470 | >=1,071,765 | <=281.7 |
| fs_pair_add_ln_value | 0.16% | 296,599,633 | >=3,389,520 | <=87.5 |

## Fixed-work matrix

Final release vs supplied main: 246.031773 -> 218.342279G (-11.254%); includes integrator merges and other lanes. Isolated column compares the two matching runtime-loop host builds.

| Workload | Main release G | Final release G | Isolated batch |
| --- | ---: | ---: | ---: |
| box2d | 1.8854 | 1.6794 | -0.198% |
| code-load | 5.3265 | 5.3732 | +0.018% |
| crypto | 0.9190 | 0.9072 | -0.075% |
| deltablue | 1.4543 | 1.2993 | -0.274% |
| earley-boyer | 1.1387 | 0.9653 | -0.489% |
| gbemu | 9.0835 | 7.6566 | -0.295% |
| mandreel | 57.3843 | 43.7391 | -0.226% |
| navier-stokes | 1.9800 | 1.9017 | -0.185% |
| pdfjs | 3.6126 | 3.2048 | -0.339% |
| raytrace | 1.4822 | 1.4431 | -0.370% |
| regexp | 4.3959 | 4.3428 | -0.145% |
| richards | 1.1982 | 0.9777 | -0.514% |
| splay | 4.2141 | 4.1169 | -0.196% |
| typescript | 17.5833 | 16.1756 | -0.681% |
| zlib | 133.0664 | 123.3309 | -0.240% |
| plb-binarytrees | 0.1554 | 0.1366 | -0.484% |
| plb-nbody | 0.4127 | 0.3866 | -0.001% |
| plb-spectral-norm | 0.3730 | 0.3368 | +0.002% |
| page | 0.3404 | 0.3425 | -0.271% |
| startup | 0.0262 | 0.0262 | -0.005% |

Six setup-subtracted Zoo kernels vs main: raytrace -2.04%, richards -17.68%, navier-stokes -4.82%, deltablue -11.02%, splay -1.66%, crypto -0.55%.

## Memory, startup and remaining costs

Isolated page before: RSS 67,728 KiB, sampled peak private 65,672 KiB, process faults 11,634.
Isolated page after: RSS 67,928 KiB, sampled peak private 65,820 KiB, process faults 11,636.
The +200 KiB RSS / +148 KiB sampled-private / +2-fault differences establish no memory improvement. Small-process RSS noise is about ±2–3 MiB.

Warm CLI startup main/final: 26.167M instructions, 26.173M instructions; least RSS 16,440/17,236 KiB, median process faults 1,205/1,200. Effectively unchanged.
Bowser base preparation, main/final: 0.933338G/0.930946G instructions; RSS and fault differences establish no improvement.
Bowser typescript preparation, main/final: 1.351254G/1.348589G instructions; RSS and fault differences establish no improvement.

Locked-core page first, F/Q: 203/370 ms, RSS 64.3/35.1 MiB, faults 11,410/8,681.
Locked-core page repeat, F/Q: 138/154 ms, RSS 63.8/35.0 MiB, faults 11,421/8,680.
Wall/CPU measurements use locked CPU 15; Zoo uses locked CPU 14, three repetitions. Host is shared; repeated wall timings and scores are noisy, so do not attribute their differences to this batch. RSS/fault gaps to QuickJS remain.

At least 200,021,400 general Number boxes remain fresh in the counted matrix (~4.47 GiB allocation traffic at the measured 24-B layout), not peak/live memory. Number type checks still repeat null/i31 tests and materialize booleans after the early guard; native disassembly is saved for a Wasmtime follow-up. No Wasmtime edits.

## Final Zoo scores

| Score | Ferroscript | QuickJS-NG | F/Q |
| --- | ---: | ---: | ---: |
| Richards | 1125 | 697 | 1.61 |
| DeltaBlue | 1222 | 645 | 1.89 |
| Crypto | 2453 | 1037 | 2.37 |
| RayTrace | 2687 | 1828 | 1.47 |
| EarleyBoyer | 5093 | 1577 | 3.23 |
| RegExp | 793 | 320 | 2.48 |
| Splay | 2706 | 1111 | 2.44 |
| SplayLatency | 2931 | 3449 | 0.85 |
| NavierStokes | 1773 | 805 | 2.20 |
| PdfJS | 3334 | 2571 | 1.30 |
| Mandreel | 923 | 919 | 1.00 |
| MandreelLatency | 7101 | 4655 | 1.53 |
| Gameboy | 8690 | 7674 | 1.13 |
| CodeLoad | 326 | 18499 | 0.02 |
| Box2D | 5169 | 4635 | 1.12 |
| zlib | 2535 | 2232 | 1.14 |
| Typescript | 25665 | 14075 | 1.82 |
