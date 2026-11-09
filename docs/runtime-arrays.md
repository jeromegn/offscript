# Runtime arrays lane

Merge baseline 651429b1. Release CLI 5968e9ab4fea4f3e; frozen main CLI 3b5e5455b04111f5; probe main a11343bd9b4fa00e. Ready runtime/units, instructions:u on CPUs 20–29; three reps, seven for Crypto/page/startup. Cold-unit memory uses five alternating reps. Shared host.

## Changes

| Commit | Change | Target result |
| --- | --- | --- |
| 8095d7e8 | Exact nonnegative i32 Array misses reuse the hole/prototype guard | Boxed misses -14.8%; integer misses -9.9% |
| ea794925 | Inline missing-element results for split/int32 readers | Missing integers -23.3–23.9% in this step |
| 040e0b23 | Reuse populated cells; keep key readers compact | Object-cell arithmetic -1.2%; Crypto restored to baseline |

Combined numeric-index micros: holes -23.7–23.9%, out-of-range int32 -30.9%, populated controls within 0.10% (typed boxed reads +0.09%). Key readers retain their old path: the extra reference parameter otherwise added a saved register and Crypto +0.50%. Named negative-key controls +0.15–0.38%; all general fallbacks remain.
No new allocations, copies, roots, caches or fields. Generation borrows format fragments and reserves their output once. Core Wasm +110 B; core text 8,577,024 B and cwasm bytes unchanged. All nine packaged native images and 4 shared unit images match loop/release native text. Receipts: target/runtime-loop-work/arrays-s8-* and target/arrays-s8-*.
Rejected small GC int32 fusion: inline saved 7.0–7.3% in micros but Zlib +0.25%; shared helper saved 5.1–5.3%, full matrix +0.061%.

## Release matrix

| Workload | Main G | Release G | Delta |
| --- | ---: | ---: | ---: |
| box2d | 1.885384 | 1.883745 | -0.087% |
| code-load | 5.325389 | 5.331656 | +0.118% |
| crypto | 0.919213 | 0.914514 | -0.511% |
| deltablue | 1.454293 | 1.454292 | -0.000% |
| earley-boyer | 1.138675 | 1.138076 | -0.053% |
| gbemu | 9.083494 | 8.781771 | -3.322% |
| mandreel | 57.384296 | 52.365572 | -8.746% |
| navier-stokes | 1.980048 | 1.955518 | -1.239% |
| pdfjs | 3.612600 | 3.539685 | -2.018% |
| raytrace | 1.482150 | 1.481915 | -0.016% |
| regexp | 4.395851 | 4.390062 | -0.132% |
| richards | 1.198206 | 1.197517 | -0.058% |
| splay | 4.214063 | 4.214042 | -0.001% |
| typescript | 17.583234 | 17.579244 | -0.023% |
| zlib | 133.059876 | 124.782440 | -6.221% |
| plb-binarytrees | 0.155375 | 0.155390 | +0.010% |
| plb-nbody | 0.412669 | 0.411169 | -0.364% |
| plb-spectral-norm | 0.372953 | 0.372110 | -0.226% |
| page | 0.340670 | 0.337954 | -0.797% |
| startup | 0.026443 | 0.026446 | +0.009% |

Total 246.024883→232.313116G (-5.573%) includes inherited trunk changes. Earlier two-step lane-only loop: +0.030%; final Crypto control is flat.
Page repeats replace the initial +2.06% cached-main comparison; source hashes and all 20 outputs match main.

## Top 50 runtime helpers

Sampled self instructions; entry counters cover 19/20 cases (spectral-norm diagnostic lacks shared-buffer support). Dynamic-unit entries remain lower bounds; inlining limits per-call attribution.
| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_get_numeric_index | 9.57% | 19,561,750,293 | >=114,645,792 | <=170.6 |
| fs_element_int32_index | 7.93% | 16,210,343,431 | N/A | N/A |
| get_variable | 5.18% | 10,582,421,786 | >=144,864,509 | <=73.1 |
| fs_bit_or | 3.64% | 7,430,799,964 | >=75,327,183 | <=98.6 |
| fs_set_numeric_number | 3.37% | 6,889,013,715 | >=71,373,966 | <=96.5 |
| fs_set_numeric_index | 3.35% | 6,850,611,895 | >=53,018,869 | <=129.2 |
| get_property_or_array_value | 3.21% | 6,552,377,587 | >=44,473,707 | <=147.3 |
| fs_read_named_property_at | 3.04% | 6,203,792,459 | >=97,411,790 | <=63.7 |
| fs_box_number | 2.93% | 5,992,694,702 | >=302,621,269 | <=19.8 |
| add | 1.87% | 3,819,804,492 | >=65,260,888 | <=58.5 |
| fs_element_split_index | 1.73% | 3,533,339,212 | >=37,331,851 | <=94.6 |
| cast_ref_to_i32_bool | 1.16% | 2,380,093,209 | >=86,450,099 | <=27.5 |
| set_property_value_at | 1.15% | 2,344,006,085 | >=24,326,120 | <=96.4 |
| fs_pair_add_rn_split | 0.86% | 1,758,595,833 | >=44,238,883 | <=39.8 |
| fs_read_method_at | 0.71% | 1,453,187,733 | >=16,802,241 | <=86.5 |
| fs_lazy_value | 0.70% | 1,426,551,727 | >=18,910,287 | <=75.4 |
| fs_call_scalar1_split | 0.68% | 1,396,129,624 | >=12,727,248 | <=109.7 |
| fs_bit_shl | 0.65% | 1,325,179,784 | >=14,426,851 | <=91.9 |
| loose_equal | 0.63% | 1,287,784,246 | >=16,154,312 | <=79.7 |
| fs_property_split_at | 0.60% | 1,230,437,891 | >=18,123,558 | <=67.9 |
| fs_string_write | 0.59% | 1,198,033,387 | >=2,895,475 | <=413.8 |
| fs_call_scalar0 | 0.54% | 1,103,523,590 | >=7,128,444 | <=154.8 |
| set_property_or_array_value | 0.50% | 1,027,949,811 | >=11,528,957 | <=89.2 |
| fs_is_uint8array | 0.49% | 994,886,816 | >=51,112,863 | <=19.5 |
| fs_bit_ushr | 0.43% | 871,209,314 | >=13,325,058 | <=65.4 |
| fs_pair_add_ln_split | 0.38% | 786,435,682 | >=14,994,211 | <=52.4 |
| fs_pair_add_ns_split | 0.37% | 750,324,720 | >=13,779,647 | <=54.5 |
| fs_read_named_property_miss | 0.35% | 714,494,420 | >=7,087,262 | <=100.8 |
| fs_pair_local_box | 0.35% | 710,050,577 | >=12,513,494 | <=56.7 |
| set_property_value_miss | 0.34% | 687,772,893 | >=6,755,024 | <=101.8 |
| fs_pair_add_rr_split | 0.34% | 687,116,328 | >=14,548,790 | <=47.2 |
| ToNumber | 0.32% | 646,398,700 | >=7,725,038 | <=83.7 |
| fs_bit_and | 0.30% | 616,120,988 | >=8,577,745 | <=71.8 |
| fs_lazy_box | 0.30% | 608,090,377 | >=17,760,124 | <=34.2 |
| fs_bitwise | 0.29% | 593,142,001 | >=3,786,053 | <=156.7 |
| fs_call_scalar1 | 0.26% | 532,354,820 | >=5,950,602 | <=89.5 |
| fs_call_scalar3 | 0.25% | 519,865,009 | >=1,365,859 | <=380.6 |
| is_null_or_undefined | 0.25% | 517,899,595 | >=58,714,969 | <=8.8 |
| fs_get_property_value_walk | 0.24% | 495,160,227 | >=1,167,538 | <=424.1 |
| fs_pair_add_nr_split | 0.23% | 478,461,146 | >=12,738,732 | <=37.6 |
| ToNumeric | 0.23% | 477,222,212 | >=12,208,767 | <=39.1 |
| fs_typedarray_get_f64_fast | 0.22% | 456,559,902 | >=5,227,582 | <=87.3 |
| sub | 0.22% | 448,241,614 | >=5,080,452 | <=88.2 |
| fs_set_number_key | 0.20% | 413,569,129 | >=4,521,641 | <=91.5 |
| fs_scalar_fallback | 0.20% | 400,523,980 | >=1,071,766 | <=373.7 |
| fs_bit_shr | 0.18% | 370,666,135 | >=4,273,122 | <=86.7 |
| fs_pair_add_lr_split | 0.18% | 360,625,803 | >=10,044,758 | <=35.9 |
| fs_call_scalar | 0.17% | 350,833,407 | >=32,320,896 | <=10.9 |
| fs_pair_less_than_ne_value | 0.17% | 350,551,411 | >=3,797,953 | <=92.3 |
| fs_pair_add_se_split | 0.17% | 344,357,975 | >=4,778,959 | <=72.1 |

## Validation and memory

473 library tests pass (22 ignored); focused modules pass default/unoptimized; encode-checked threshold-2 and independent-inf corpora each pass 4 variants. All 20 release outputs match main.
No Test262 suite/runner ran. An initial misplaced ignored-test filter selected unrelated manual probes (nine missing-input failures, including a source audit); exact reruns pass. The uncommitted missing-cast trial failed Wasm validation and was corrected.
Cold units/ready runtime; private dirty peaks sampled every 2 ms (approximate). RSS deltas below 3 MiB are host noise; no resident-memory win established.

| Metric | Main | Release |
| --- | ---: | ---: |
| Cold page instructions G | 1.151 | 1.153 |
| Cold page faults | 11308.000 | 11336.000 |
| Page minimum peak RSS MiB | 63.867 | 66.031 |
| Page private dirty MiB | 40.832 | 40.574 |
| Cold startup instructions M | 101.799 | 101.806 |

Warm startup: 26.336→26.344M instructions; faults 1111→1115; min peak RSS 18.77→18.00 MiB.
Bowser base: 0.933355→0.933483G (+0.014%); faults 9272→9250. Bowser typescript: 1.351257→1.351430G (+0.013%); faults 14982→14949.

## QuickJS-NG

Three-run medians under CPU 15 locks (comparison and Zoo); original Zoo harness, warm default Ferro. Wall scores remain load-sensitive.

| Workload | Wall s (F / Q) | Peak MiB (F / Q) | Faults (F / Q) |
| --- | ---: | ---: | ---: |
| prepare print(0) | 0.010 / 0.002 | 29.6 / 3.5 | 1,616 / 258 |
| prepare base.js | 0.116 / 0.148 | 59.3 / 35.0 | 10,003 / 8,630 |
| prepare typescript.js | 0.176 / 0.217 | 81.0 / 66.2 | 17,206 / 16,664 |
| page (prepare + run) | 0.167 / 0.168 | 64.2 / 35.1 | 11,415 / 8,679 |

| Zoo score | Ferro | QuickJS | F/Q |
| --- | ---: | ---: | ---: |
| Richards | 2,070 | 1,177 | 1.76 |
| DeltaBlue | 1,997 | 1,156 | 1.73 |
| Crypto | 3,167 | 1,197 | 2.65 |
| RayTrace | 2,413 | 1,431 | 1.69 |
| EarleyBoyer | 5,117 | 2,093 | 2.44 |
| RegExp | 826 | 384 | 2.15 |
| Splay | 5,501 | 2,947 | 1.87 |
| SplayLatency | 4,709 | 5,413 | 0.87 |
| NavierStokes | 5,803 | 1,796 | 3.23 |
| PdfJS | 4,372 | 4,557 | 0.96 |
| Mandreel | 610 | 834 | 0.73 |
| MandreelLatency | 4,331 | 4,578 | 0.95 |
| Gameboy | 8,168 | 7,794 | 1.05 |
| CodeLoad | 318 | 17,953 | 0.02 |
| Box2D | 5,189 | 4,661 | 1.11 |
| zlib | 2,083 | 2,202 | 0.95 |
| Typescript | 23,512 | 13,864 | 1.70 |

Next: boxed/numeric indexed reads still dominate; native brand/null/tag checks remain expensive. Wasmtime codegen changes need their own lane and profile evidence.
Remaining: RSS/fault gap versus QuickJS; timed Zoo deficits: SplayLatency, PdfJS, Mandreel, MandreelLatency, CodeLoad, zlib.
