# Numeric runtime performance

Fresh isolated matrix: **247.569048 -> 245.545315G instructions (-0.8174%)**. Native runtime text: **8,572,928 -> 8,568,832 B**.
Release vs frozen supplied main: **246.031773 -> 242.039477G (-1.6227%)**. This comparison includes integrator merges; the isolated comparison measures this session only.
Guest-only samples (runtime + unit objects): 215.901843 -> 214.008214G (-0.8771%); release samples 214.056592G. Sampling error applies; matching-host process counters above are exact.
No resident-memory win established. Zero was already pooled; the direct-zero path saves lookup/conversion work, not allocation traffic.

| Commit | Change | Isolated matrix | Native text |
| --- | --- | ---: | ---: |
| fa3ac4ad | IEEE magnitude truthiness | -0.0144% | -20,480 B |
| 17e0909d | outline addition coercion, retain primitive dispatch | -0.4761% | +4,096 B |
| 8e1d231d | direct zero inside existing small-number guards | -0.2428% | +16,384 B |
| 4ff193ad | convert proven Number payloads directly in bitwise fallbacks | -0.0842% | -4,096 B |
| b2750ebc | diagnostic zero/one boxing bins | fixture checked | diagnostic only |
| d0846110 | private workload/profile caches, untimed profiler priming | final matrix repeated | no guest change |

Per-commit receipts use the original cache policy; the fresh aggregate above uses isolated workload caches. Earlier warm-page/startup counts shifted after additional priming; the cause is not fully attributed. Fixed-input process counters use matching host profiles. Helper self instructions are sampled estimates and include inlining.
Micro evidence: truthiness saves 1 instruction/Number branch; primitive string addition saves 42/op, wrapper addition costs 17. Zero hits save 20/Number and 7/int32; large/negative Number misses are unchanged. Binary bitwise coercions save 52/op; numeric bit-not saves 2, coerced bit-not costs 1. Ordinary Number binary operations are unchanged.
The rejected Number-only addition wrapper reduced its frame 160 -> 32 B but slowed spectral-norm 1.16% through inlining. The retained string dispatch keeps the original 160-byte frame. Front-loaded zero guards achieved only -0.11%; range guards give -0.243%. Small nonzero checks cost Crypto +0.41% and spectral-norm +0.41% in the complete isolated batch.

## Validation and iteration

473 library tests pass (22 ignored); 14 focused whole-module JS variants pass across default/unoptimized configurations. Exact encode-checked threshold-2 corpus: 14 variants, 96 interpreter entries, 56 compilations, zero failures. Independent inf corpus: 14 variants, zero regressions. No Test262 cases or runner invoked.
One misplaced Rust filter selected unrelated ignored diagnostics with missing-input failures; the corrected exact selections pass. `scripts/agents.py check --path .` passes.
Runtime-loop/release runtime Wasm/native text, all 20 initial unit Wasm files and 38 native text sections match byte for byte. Fast helper builds 74–101 s, release CLI/probe about 123 s each, excluding shared-slot queues. Run `scripts/runtime-loop.sh --label LABEL --reps 3`; all scratch stays in target/.
Twenty fixed workloads cover 15 Zoo files/17 scores, PLB binarytrees/nbody/spectral-norm, page and startup. Runtime preparation and unit priming precede counters. Workloads/profiling use independent caches seeded from the ready runtime; CPUs 20–29. Wall scores use locked CPU 15 on the shared host.

## Top 50 runtime helpers, final release

Calls cover 19/20 workloads; the diagnostic spectral-norm lacks SharedArrayBuffer (normal CLI passes). All counts are lower bounds; instructions/entry are upper estimates. Dynamic-unit-local helpers may be uncounted.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_get_numeric_index | 8.08% | 17,301,477,018 | >=114,759,051 | <=150.8 |
| fs_element_int32_index | 8.00% | 17,116,180,400 | >=0 | N/A |
| get_variable | 5.16% | 11,055,734,610 | >=144,864,509 | <=76.3 |
| fs_bit_or | 3.40% | 7,269,022,235 | >=75,327,183 | <=96.5 |
| fs_typedarray_set_f64_fast | 3.16% | 6,759,788,347 | >=80,619,234 | <=83.8 |
| fs_read_named_property_at | 3.14% | 6,719,415,396 | >=97,411,809 | <=69.0 |
| get_property_or_array_value | 3.03% | 6,491,862,023 | >=44,473,728 | <=146.0 |
| add | 2.60% | 5,565,441,549 | >=65,260,888 | <=85.3 |
| fs_set_numeric_number | 2.37% | 5,078,664,752 | >=71,374,108 | <=71.2 |
| fs_set_numeric_index | 1.90% | 4,070,836,353 | >=53,018,869 | <=76.8 |
| fs_box_number | 1.86% | 3,979,022,457 | >=302,621,803 | <=13.1 |
| fs_element_split_index | 1.73% | 3,709,105,397 | >=37,331,857 | <=99.4 |
| fs_typedarray_get_f64_fast | 1.60% | 3,423,861,896 | >=45,024,048 | <=76.0 |
| cast_ref_to_i32_bool | 1.31% | 2,811,529,472 | >=86,450,105 | <=32.5 |
| set_property_value_at | 0.99% | 2,119,692,491 | >=24,326,111 | <=87.1 |
| fs_lazy_value | 0.94% | 2,009,294,717 | >=18,910,301 | <=106.3 |
| fs_pair_add_rn_split | 0.83% | 1,782,733,839 | >=44,238,883 | <=40.3 |
| fs_read_method_at | 0.75% | 1,594,952,864 | >=16,802,255 | <=94.9 |
| fs_bit_shl | 0.74% | 1,585,764,675 | >=14,426,851 | <=109.9 |
| fs_call_scalar1_split | 0.66% | 1,407,997,177 | >=12,727,248 | <=110.6 |
| fs_pair_add_ln_split | 0.56% | 1,190,483,211 | >=14,994,211 | <=79.4 |
| fs_string_write | 0.51% | 1,081,382,970 | >=2,895,475 | <=373.5 |
| loose_equal | 0.49% | 1,058,785,949 | >=16,154,312 | <=65.5 |
| fs_property_split_at | 0.49% | 1,048,528,876 | >=18,123,535 | <=57.9 |
| fs_is_uint8array | 0.47% | 1,004,949,775 | >=51,112,863 | <=19.7 |
| fs_read_named_property_miss | 0.47% | 998,052,411 | >=7,087,262 | <=140.8 |
| fs_bit_ushr | 0.46% | 987,533,486 | >=13,325,058 | <=74.1 |
| set_property_or_array_value | 0.44% | 938,511,811 | >=11,528,955 | <=81.4 |
| fs_call_scalar0 | 0.40% | 852,724,599 | >=7,128,444 | <=119.6 |
| set_property_value_miss | 0.37% | 793,944,731 | >=6,755,024 | <=117.5 |
| fs_call_scalar1 | 0.34% | 728,240,103 | >=5,950,602 | <=122.4 |
| fs_pair_add_ns_split | 0.34% | 719,964,370 | >=13,779,647 | <=52.2 |
| fs_pair_local_box | 0.32% | 675,141,333 | >=12,513,485 | <=54.0 |
| fs_lazy_box | 0.31% | 653,952,348 | >=17,760,138 | <=36.8 |
| fs_bitwise | 0.28% | 596,544,463 | >=3,786,053 | <=157.6 |
| ToNumber | 0.25% | 531,036,115 | >=7,725,038 | <=68.7 |
| fs_call_scalar3 | 0.24% | 520,410,481 | >=1,365,859 | <=381.0 |
| ToNumeric | 0.24% | 516,306,062 | >=12,209,063 | <=42.3 |
| fs_pair_add_nr_split | 0.23% | 494,128,112 | >=12,738,732 | <=38.8 |
| fs_bit_and | 0.23% | 484,785,214 | >=8,577,745 | <=56.5 |
| fs_local_string_method_at | 0.23% | 483,200,122 | >=3,844,858 | <=125.7 |
| fs_pair_add_rr_split | 0.22% | 462,090,264 | >=14,548,790 | <=31.8 |
| sub | 0.21% | 458,128,551 | >=5,080,452 | <=90.2 |
| ToPrimitive | 0.20% | 438,369,774 | >=7,412,930 | <=59.1 |
| is_null_or_undefined | 0.20% | 434,061,675 | >=58,714,988 | <=7.4 |
| fs_bit_shr | 0.18% | 390,942,732 | >=4,273,122 | <=91.5 |
| fs_scalar_fallback | 0.18% | 384,589,120 | >=1,071,766 | <=358.8 |
| strict_equal | 0.18% | 379,601,974 | >=4,980,556 | <=76.2 |
| fs_call_scalar2 | 0.18% | 377,984,369 | >=3,267,792 | <=115.7 |
| less_than | 0.17% | 360,811,453 | >=6,883,679 | <=52.4 |

## Fixed-work instructions

| Workload | Main G | Release G | Isolated batch |
| --- | ---: | ---: | ---: |
| box2d | 1.8854 | 1.8572 | -0.433% |
| code-load | 5.3265 | 5.3245 | -0.187% |
| crypto | 0.9190 | 0.9191 | +0.411% |
| deltablue | 1.4543 | 1.4550 | +0.050% |
| earley-boyer | 1.1387 | 1.1388 | +0.006% |
| gbemu | 9.0835 | 9.0289 | -0.491% |
| mandreel | 57.3843 | 56.3760 | -0.538% |
| navier-stokes | 1.9800 | 1.9241 | -0.093% |
| pdfjs | 3.6126 | 3.5919 | -0.291% |
| raytrace | 1.4822 | 1.4705 | -0.463% |
| regexp | 4.3959 | 4.3948 | +0.041% |
| richards | 1.1982 | 1.1960 | -0.109% |
| splay | 4.2141 | 4.1661 | -0.431% |
| typescript | 17.5833 | 17.5727 | -0.025% |
| zlib | 133.0664 | 130.3577 | -1.217% |
| plb-binarytrees | 0.1554 | 0.1548 | -0.387% |
| plb-nbody | 0.4127 | 0.3989 | +0.180% |
| plb-spectral-norm | 0.3730 | 0.3440 | +0.415% |
| page | 0.3404 | 0.3425 | -0.173% |
| startup | 0.0262 | 0.0262 | -0.057% |

Six setup-subtracted Zoo instruction kernels vs supplied main: raytrace -1.121%, richards +0.401%, navier-stokes -2.223%, deltablue -0.006%, splay -0.116%, crypto -1.712%.

## Page, preparation, startup and remaining costs

Isolated batch, ready runtime/cold units (7 runs): 1.276066 -> 1.267396G; faults 11,592 -> 11,596; least RSS 65.70 -> 66.23 MiB; least sampled private 63.58 -> 63.64 MiB.
Release vs supplied main, ready runtime/cold units (7 runs): 1.147328 -> 1.153667G; faults 11,435 -> 11,416; least RSS 63.70 -> 64.21 MiB; least sampled private 61.61 -> 62.14 MiB.
Bowser base preparation (ready runtime, 3 runs): 0.933352 -> 0.933442G; perf user faults 9,163 -> 9,162.
Bowser typescript preparation (ready runtime, 3 runs): 1.351382 -> 1.351175G; perf user faults 14,836 -> 14,851.
Warm startup: isolated 26.885501 -> 26.870158M instructions; supplied main/release 26.166690/26.193231M. Nine direct-RSS runs: least 15.89/16.01 MiB, median faults 1,210/1,201. RSS changes below 3 MiB are inconclusive on this host.
Locked CPU-15 page head-to-head (7 runs): Ferroscript/QuickJS wall 584/723 ms, CPU 285/313 ms, least RSS 66.1/35.1 MiB, faults 11,382/8,680. Shared-host wall times are noisy; no isolated wall-score claim.
Diagnostic Number boxes: 302,621,803; positive pool hits 102,600,632, positive zero 41,299,038. At least 200,021,171 fresh Number boxes remain (about 4.47 GiB allocation traffic before GC), not resident memory. Known-count fixture validates 2,000 zeros, 2,000 ones, 10,000 pool hits.
No new guest copy, per-operation allocation, queue, host crossing or unit-format change. The measured runtime reuses its existing zero root (1,465 globals before/after); unusual modules add at most one immutable Number root for the instance lifetime. Outlining adds one fixed helper; diagnostic bins add four i64 globals only to instrumented artifacts.
Remaining work: indexed access belongs to runtime-arrays; named/scope access to runtime-props. Box traffic supports coordinated unboxed-value work there. Native number guards still materialize booleans; ToInt32 still tests conversion traps after a range guard excludes them. Consider Wasmtime branch/range fusion with the saved native listings; no Wasmtime edits here. Peak RSS/fault gaps remain.

## Zoo scores

Three-run medians, locked CPU 15. This shared host is noisy (largest score max/min 3.36x); these are final-build head-to-head scores, not isolated deltas.

| Score | Ferroscript | QuickJS-NG | F/Q |
| --- | ---: | ---: | ---: |
| Richards | 1,594 | 1,118 | 1.43 |
| DeltaBlue | 1,564 | 1,001 | 1.56 |
| Crypto | 2,869 | 1,201 | 2.39 |
| RayTrace | 3,879 | 2,413 | 1.61 |
| EarleyBoyer | 6,552 | 2,555 | 2.56 |
| RegExp | 819 | 219 | 3.74 |
| Splay | 6,004 | 2,624 | 2.29 |
| SplayLatency | 5,461 | 7,825 | 0.70 |
| NavierStokes | 5,518 | 1,762 | 3.13 |
| PdfJS | 7,384 | 5,188 | 1.42 |
| Mandreel | 1,157 | 956 | 1.21 |
| MandreelLatency | 9,198 | 5,831 | 1.58 |
| Gameboy | 8,528 | 8,045 | 1.06 |
| CodeLoad | 336 | 19,714 | 0.02 |
| Box2D | 5,544 | 4,875 | 1.14 |
| zlib | 2,179 | 1,855 | 1.17 |
| Typescript | 23,195 | 13,463 | 1.72 |

Receipts: `target/runtime-loop-work/numbers7-*`. Frozen main CLI SHA 3b5e5455b04111f5; release 147cb4ee8fece54c. Source base 0250f5e4; numeric code ends at 4ff193ad. No merge/rebase/push.
