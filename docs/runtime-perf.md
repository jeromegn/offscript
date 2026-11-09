# Numeric runtime performance

Isolated session: **245.554592 -> 245.003359G instructions (-0.2245%)** over 20 fixed workloads.
Release vs supplied frozen main: **246.031773 -> 241.493494G (-1.8446%)**; this includes earlier numeric work and integrator merges. No resident-memory improvement established.

| Commit | Change | Isolated instructions |
| --- | --- | ---: |
| f3e5ae00 | reuse unchanged Number for nonzero OR | -0.0210% |
| 7a0f9ef6 | decode ToNumber immediate payload once | -0.2035% |

Matrix runtime/unit priming is untimed; cold-page and preparation counters include unit compilation with a ready runtime. Fixed work runs in parallel on CPUs 20–29. Whole-process counters compare matching host profiles. Guest helper estimates are sampled and include inlining.
Runtime-loop/release runtime Wasm/native text, 20 initial unit Wasm files and 38 native sections match byte for byte. Runtime-loop builds took 81–201 s; release CLI 300 s, excluding slot queues.
Runtime Wasm 1,572,921 -> 1,572,922 B; native text stays 8,568,832 B; serialized runtime stays 12,247,608 B. Globals/functions remain 1,465/4,139.
No new guest copies, queues, caches, retained roots or host crossings. Number primitives remain immutable; coercion fallbacks and operand order remain intact.
OR micros: unchanged nonzero results save 34 instructions/op; changed/fractional results cost 2, zero saves 1. Five-run repeats: zlib -0.0582%, TypeScript +0.1332%.
ToNumber micros: false saves 47/op, true 72, null 19, strings 77, wrappers 81; Number costs 1, undefined 2. Its native body shrinks 117 B; its frame stays 112 B.
Rejected: four extra bitwise cast guards (flat native bodies); integer-first OR test (+0.1163% matrix); primitive addition redispatch (+0.0744%). ToNumber outlining declined the lowered body and emitted identical runtime bytes; prototype removed.
473 library tests pass (22 ignored); 12 focused JS variants pass. Fresh encode-checked threshold-2 corpus: 14 variants, 118 interpreter entries, 44 compilations, zero failures. Independent inf corpus: 14 variants pass. No Test262 run.
A misplaced Rust filter initially selected unrelated ignored diagnostics (nine missing-input failures); corrected exact selections pass. Repository agent check passes.

## Top 50 runtime helpers, final release

Calls cover 19/20 workloads: the diagnostic host lacks SharedArrayBuffer for spectral norm, which passes in the CLI. Calls are lower bounds; instructions/call are sampled upper estimates. Dynamic-unit-local helpers may be uncounted.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_get_numeric_index | 9.37% | 19,981,682,574 | >=114,759,054 | <=174.1 |
| fs_element_int32_index | 7.44% | 15,857,940,581 | >=0 | N/A |
| get_variable | 5.28% | 11,251,144,264 | >=144,864,509 | <=77.7 |
| fs_typedarray_set_f64_fast | 3.48% | 7,424,852,990 | >=80,619,234 | <=92.1 |
| fs_read_named_property_at | 3.29% | 7,010,068,488 | >=97,411,803 | <=72.0 |
| get_property_or_array_value | 3.11% | 6,629,585,489 | >=44,473,727 | <=149.1 |
| fs_bit_or | 2.93% | 6,253,490,374 | >=75,327,183 | <=83.0 |
| fs_set_numeric_number | 2.25% | 4,785,934,521 | >=71,374,150 | <=67.1 |
| add | 2.17% | 4,620,998,688 | >=65,260,885 | <=70.8 |
| fs_set_numeric_index | 2.10% | 4,483,036,337 | >=53,018,850 | <=84.6 |
| fs_element_split_index | 2.07% | 4,409,976,168 | >=37,331,824 | <=118.1 |
| fs_box_number | 1.81% | 3,848,244,596 | >=302,621,929 | <=12.7 |
| fs_typedarray_get_f64_fast | 1.80% | 3,831,467,474 | >=45,024,048 | <=85.1 |
| fs_pair_add_rr_split | 1.25% | 2,660,020,930 | >=14,548,790 | <=182.8 |
| cast_ref_to_i32_bool | 1.23% | 2,622,787,515 | >=86,450,108 | <=30.3 |
| set_property_value_at | 1.15% | 2,445,618,353 | >=24,326,110 | <=100.5 |
| fs_lazy_value | 0.86% | 1,834,615,054 | >=18,910,306 | <=97.0 |
| fs_call_scalar1_split | 0.74% | 1,584,687,946 | >=12,727,247 | <=124.5 |
| fs_read_method_at | 0.71% | 1,505,546,205 | >=16,802,254 | <=89.6 |
| fs_is_uint8array | 0.70% | 1,482,221,376 | >=51,112,863 | <=29.0 |
| fs_property_split_at | 0.58% | 1,243,217,036 | >=18,123,541 | <=68.6 |
| fs_bit_shl | 0.58% | 1,236,792,389 | >=14,426,851 | <=85.7 |
| fs_pair_add_rn_split | 0.57% | 1,214,379,334 | >=44,238,883 | <=27.5 |
| loose_equal | 0.56% | 1,196,055,906 | >=16,154,311 | <=74.0 |
| fs_pair_add_ln_split | 0.51% | 1,092,959,115 | >=14,994,211 | <=72.9 |
| set_property_or_array_value | 0.51% | 1,086,450,119 | >=11,528,960 | <=94.2 |
| fs_string_write | 0.50% | 1,064,925,330 | >=2,895,471 | <=367.8 |
| fs_pair_add_ns_split | 0.42% | 891,547,479 | >=13,779,647 | <=64.7 |
| fs_lazy_box | 0.40% | 850,624,479 | >=17,760,143 | <=47.9 |
| set_property_value_miss | 0.39% | 840,834,479 | >=6,755,023 | <=124.5 |
| fs_call_scalar0 | 0.39% | 838,700,439 | >=7,128,443 | <=117.7 |
| fs_read_named_property_miss | 0.38% | 802,678,426 | >=7,087,252 | <=113.3 |
| fs_bit_and | 0.30% | 631,043,792 | >=8,577,725 | <=73.6 |
| fs_call_scalar1 | 0.29% | 624,119,877 | >=5,950,601 | <=104.9 |
| fs_pair_local_box | 0.28% | 604,502,252 | >=12,513,466 | <=48.3 |
| fs_bit_ushr | 0.27% | 573,017,513 | >=13,325,058 | <=43.0 |
| fs_bitwise | 0.26% | 559,757,451 | >=3,786,053 | <=147.8 |
| ToPrimitive | 0.24% | 519,553,639 | >=7,412,930 | <=70.1 |
| fs_get_property_value_walk | 0.23% | 496,262,320 | >=1,167,537 | <=425.1 |
| is_null_or_undefined | 0.22% | 466,044,058 | >=58,714,992 | <=7.9 |
| strict_equal | 0.22% | 462,547,504 | >=4,980,556 | <=92.9 |
| sub | 0.21% | 441,639,282 | >=5,080,451 | <=86.9 |
| fs_call_scalar2 | 0.18% | 381,151,909 | >=3,267,791 | <=116.6 |
| ToNumeric | 0.17% | 365,833,585 | >=12,209,138 | <=30.0 |
| fs_call_scalar | 0.17% | 352,750,518 | >=32,320,890 | <=10.9 |
| fs_pair_add_lr_split | 0.16% | 345,069,256 | >=10,044,758 | <=34.4 |
| less_than | 0.16% | 343,476,266 | >=6,883,678 | <=49.9 |
| fs_read_own_entry_at | 0.15% | 321,709,643 | >=2,196,738 | <=146.4 |
| fs_compact_append | 0.15% | 316,435,399 | >=1,998,628 | <=158.3 |
| is_primitive | 0.15% | 314,382,454 | >=7,915,625 | <=39.7 |

## Fixed workloads

| Workload | Main G | Release G | Isolated session |
| --- | ---: | ---: | ---: |
| box2d | 1.8854 | 1.8515 | -0.241% |
| code-load | 5.3265 | 5.3244 | -0.184% |
| crypto | 0.9190 | 0.9191 | +0.001% |
| deltablue | 1.4543 | 1.4550 | -0.000% |
| earley-boyer | 1.1387 | 1.1388 | -0.001% |
| gbemu | 9.0835 | 9.0290 | -0.005% |
| mandreel | 57.3843 | 56.3599 | -0.025% |
| navier-stokes | 1.9800 | 1.9241 | -0.000% |
| pdfjs | 3.6126 | 3.5915 | -0.011% |
| raytrace | 1.4822 | 1.4703 | +0.001% |
| regexp | 4.3959 | 4.3948 | +0.000% |
| richards | 1.1982 | 1.1965 | +0.036% |
| splay | 4.2141 | 4.1661 | +0.012% |
| typescript | 17.5833 | 17.5878 | +0.132% |
| zlib | 133.0664 | 129.8212 | -0.414% |
| plb-binarytrees | 0.1554 | 0.1548 | +0.002% |
| plb-nbody | 0.4127 | 0.3989 | +0.001% |
| plb-spectral-norm | 0.3730 | 0.3440 | +0.000% |
| page | 0.3404 | 0.3397 | -0.738% |
| startup | 0.0262 | 0.0262 | +0.001% |

Setup-subtracted Zoo instruction kernels vs supplied main: raytrace +0.812%, richards +1.761%, navier-stokes -1.768%, deltablue +1.242%, splay -1.240%, crypto -0.064%.

## Memory, preparation and startup

Isolated loop builds, ready runtime/cold page units: 1.277041 -> 1.267828G; faults 11,596 -> 11,599; least RSS 66.00 -> 66.14 MiB; sampled private 63.85 -> 64.05 MiB (5 runs).
Release vs main, ready runtime/cold page units: 1.151214 -> 1.148920G; faults 11,417 -> 11,296; least RSS 64.38 -> 64.06 MiB; sampled private 62.42 -> 62.02 MiB (7 runs).
Bowser base preparation vs main, ready runtime (3 runs): 0.933512 -> 0.931687G; process faults 11,508 -> 11,592; least RSS 61.61 -> 57.51 MiB. RSS deltas are not attributed to these guest-only edits.
Bowser typescript preparation vs main, ready runtime (3 runs): 1.351741 -> 1.345897G; process faults 18,538 -> 18,807; least RSS 82.61 -> 79.56 MiB. RSS deltas are not attributed to these guest-only edits.
Warm startup vs main: 26.166690 -> 26.174709M instructions; least direct RSS 15.55 -> 17.09 MiB; median faults 1,205 -> 1,184 (9 runs). RSS differences below 3 MiB are inconclusive on this host.
Locked CPU-14 head-to-head, ready runtimes, seven runs; all pairs below are Ferroscript/QuickJS-NG medians (RSS is least):
prepare print(0): wall 19/5 ms; CPU 17/3 ms; RSS 30.4/3.4 MiB; process faults 1,562/258.
prepare base.js: wall 188/254 ms; CPU 186/244 ms; RSS 60.1/34.9 MiB; process faults 9,942/8,630.
prepare typescript.js: wall 315/387 ms; CPU 314/380 ms; RSS 81.3/66.2 MiB; process faults 17,156/16,666.
page (prepare + run): wall 165/182 ms; CPU 164/177 ms; RSS 63.6/35.0 MiB; process faults 11,407/8,680.
Fresh counters vs prior byte-identical-runtime baseline: int32 boxing-helper entries 32,752,223 -> 32,645,732; fewer helper entries do not all imply fewer allocations. General Number boxes still include at least 200,021,408 fresh boxes, about 4.47 GiB allocation traffic before GC, not resident memory.
Remaining: property/index helpers dominate and belong to runtime-props/runtime-arrays. Coordinate unboxed values across those boundaries using the boxing evidence. ToNumber still reserves a 112 B frame; ToInt32 still emits overflow checks after its magnitude guard. No Wasmtime changes here.

## Zoo scores

Three-run medians, locked CPU 14 on the shared host; these are final-build head-to-head scores, not isolated speedups.

| Score | Ferroscript | QuickJS-NG | F/Q |
| --- | ---: | ---: | ---: |
| Richards | 1,238 | 914 | 1.35 |
| DeltaBlue | 1,218 | 891 | 1.37 |
| Crypto | 2,496 | 1,034 | 2.41 |
| RayTrace | 1,003 | 968 | 1.04 |
| EarleyBoyer | 1,703 | 628 | 2.71 |
| RegExp | 816 | 374 | 2.18 |
| Splay | 6,397 | 3,001 | 2.13 |
| SplayLatency | 5,389 | 7,169 | 0.75 |
| NavierStokes | 2,416 | 1,085 | 2.23 |
| PdfJS | 7,670 | 5,320 | 1.44 |
| Mandreel | 366 | 418 | 0.88 |
| MandreelLatency | 2,698 | 2,865 | 0.94 |
| Gameboy | 8,346 | 8,001 | 1.04 |
| CodeLoad | 358 | 19,787 | 0.02 |
| Box2D | 5,780 | 4,998 | 1.16 |
| zlib | 1,939 | 1,907 | 1.02 |
| Typescript | 25,090 | 10,940 | 2.29 |

Largest Zoo max/min score ratio: 3.57x; wall scores are noisy. Receipts: `target/runtime-loop-work/numbers8-*`. Main/release CLI SHA: 3b5e5455b04111f5/d15021e4d5893dd6. Source base 651d9376; numeric code ends at 7a0f9ef6. No merge/rebase/push.
