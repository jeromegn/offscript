# Runtime arrays lane

Baseline: merge 56b3d9e6. Final release CLI 2e35c0c5afdac4db; frozen main CLI 7093ff1356d68339. Artifacts: target/runtime-loop-work/arrays-s7-* and target/arrays-s7-*. Ready runtime/units; instructions:u, CPUs 20–29.
Wall scores: locked CPU 15; QuickJS page/preparation: locked CPU 14. Shared host; three repetitions.

## Accepted changes

| Commit / change | Before G | After G | Isolated |
| --- | ---: | ---: | ---: |
| 73a44634: kind-first GC storage dispatch | 238.576948 | 238.411141 | -0.069% |
| 7cdff362: attached fixed-buffer lengths | 238.411141 | 238.396053 | -0.006% |
| ab3df377: boxed Array hole cast branches | 238.396053 | 238.374228 | -0.009% |

Lane-only **-0.085%**; release vs frozen main **-11.630%**, including inherited trunk changes.
Small byte reads -2.07–2.18%; Int32 reads -1.04–1.11%; byte/Int32 boxed stores -1.42%/-0.72%.
Fixed-buffer length micros -0.63–0.74%; resizable controls +0.07–0.08%. Boxed cell reads/writes -0.70–0.88%.
No added allocations, copies, caches, roots or object fields. Core Wasm +72 B; core cwasm +32 B; native text stays 8,593,408 B. All 9 packaged native images and all 44 release unit objects match loop native text, including the formatting-nop correction.

## Fixed-work matrix

| Workload | Before loop G | After loop G | Isolated | Release G | vs main |
| --- | ---: | ---: | ---: | ---: | ---: |
| box2d | 1.954044 | 1.951959 | -0.107% | 1.909539 | -1.582% |
| code-load | 5.757238 | 5.758194 | +0.017% | 5.330591 | +0.042% |
| crypto | 1.097973 | 1.098040 | +0.006% | 1.094564 | -4.375% |
| deltablue | 1.459330 | 1.459256 | -0.005% | 1.454295 | -1.457% |
| earley-boyer | 1.229829 | 1.228971 | -0.070% | 1.138144 | -0.976% |
| gbemu | 9.264227 | 9.108934 | -1.676% | 9.021156 | -6.605% |
| mandreel | 52.939147 | 52.938778 | -0.001% | 52.891705 | -13.380% |
| navier-stokes | 1.956902 | 1.956896 | -0.000% | 1.957229 | -8.392% |
| pdfjs | 3.911275 | 3.876642 | -0.885% | 3.579375 | -4.510% |
| raytrace | 1.486485 | 1.486070 | -0.028% | 1.484172 | -2.836% |
| regexp | 4.416924 | 4.411476 | -0.123% | 4.391197 | -1.173% |
| richards | 1.200452 | 1.200450 | -0.000% | 1.197795 | -1.430% |
| splay | 5.027945 | 5.026746 | -0.024% | 4.214241 | +4.945% |
| typescript | 18.509454 | 18.505193 | -0.023% | 17.591257 | -0.076% |
| zlib | 126.931363 | 126.928561 | -0.002% | 126.319395 | -14.659% |
| plb-binarytrees | 0.173696 | 0.173705 | +0.005% | 0.170742 | -1.205% |
| plb-nbody | 0.413650 | 0.412306 | -0.325% | 0.411324 | -1.850% |
| plb-spectral-norm | 0.374850 | 0.374852 | +0.000% | 0.373701 | -2.917% |
| page | 0.445284 | 0.450344 | +1.137% | 0.342968 | -0.138% |
| startup | 0.026879 | 0.026856 | -0.084% | 0.026170 | +0.384% |
Initial loop page +1.14% does not hold against the seven-rep baseline control (+0.017%). Frozen-main Splay +4.95% is inherited: lane-only -0.024%. Splay host samples: main GC collect/slide 1.709G; final marker-drain/slide 1.992G. Wasmtime is outside this lane.

## Top 50 runtime helpers

Sampled self instructions; entry counters cover 19/20 workloads (spectral-norm diagnostic throws on its shared-buffer workload).
Counts are lower bounds; generated dynamic-unit entries are uninstrumented. Instructions/entry are estimates affected by inlining.
| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_get_numeric_index | 9.56% | 19,778,063,073 | >=114,759,051 | <=172.3 |
| fs_element_int32_index | 8.00% | 16,540,283,615 | N/A | N/A |
| get_variable | 4.87% | 10,079,248,726 | >=144,864,509 | <=69.6 |
| fs_set_numeric_number | 3.50% | 7,247,198,950 | >=71,374,106 | <=101.5 |
| fs_box_number | 3.31% | 6,839,627,137 | >=302,621,765 | <=22.6 |
| get_property_or_array_value | 3.27% | 6,764,593,639 | >=44,473,728 | <=152.1 |
| fs_set_numeric_index | 3.23% | 6,688,039,913 | >=53,018,850 | <=126.1 |
| fs_bit_or | 3.22% | 6,654,910,295 | >=75,327,183 | <=88.3 |
| fs_read_named_property_at | 2.99% | 6,187,847,305 | >=97,411,793 | <=63.5 |
| fs_element_split_index | 2.29% | 4,739,965,193 | >=37,331,819 | <=127.0 |
| add | 1.74% | 3,601,679,479 | >=65,260,888 | <=55.2 |
| cast_ref_to_i32_bool | 1.16% | 2,400,896,473 | >=86,450,097 | <=27.8 |
| set_property_value_at | 1.11% | 2,291,432,616 | >=24,326,110 | <=94.2 |
| fs_pair_add_rn_split | 1.02% | 2,113,402,778 | >=44,238,883 | <=47.8 |
| fs_read_method_at | 0.79% | 1,637,653,762 | >=16,802,250 | <=97.5 |
| fs_lazy_value | 0.72% | 1,481,489,477 | >=18,910,301 | <=78.3 |
| fs_call_scalar1_split | 0.70% | 1,445,660,045 | >=12,727,247 | <=113.6 |
| fs_string_write | 0.59% | 1,218,705,335 | >=2,895,472 | <=420.9 |
| fs_pair_add_ns_split | 0.59% | 1,211,760,417 | >=13,779,647 | <=87.9 |
| fs_is_uint8array | 0.57% | 1,173,768,451 | >=51,112,863 | <=23.0 |
| fs_property_split_at | 0.56% | 1,156,443,260 | >=18,123,523 | <=63.8 |
| set_property_or_array_value | 0.50% | 1,037,141,861 | >=11,528,952 | <=90.0 |
| fs_bit_shl | 0.50% | 1,036,792,949 | >=14,426,851 | <=71.9 |
| set_property_value_miss | 0.48% | 986,663,519 | >=6,755,023 | <=146.1 |
| loose_equal | 0.44% | 904,320,778 | >=16,154,312 | <=56.0 |
| fs_pair_add_ln_split | 0.43% | 879,912,356 | >=14,994,211 | <=58.7 |
| fs_call_scalar0 | 0.39% | 810,976,150 | >=7,128,443 | <=113.8 |
| is_null_or_undefined | 0.38% | 791,872,050 | >=58,714,985 | <=13.5 |
| ToPrimitive | 0.38% | 790,686,674 | >=12,300,699 | <=64.3 |
| fs_pair_add_rr_split | 0.38% | 788,277,636 | >=14,548,790 | <=54.2 |
| fs_bit_ushr | 0.38% | 781,266,302 | >=13,325,058 | <=58.6 |
| fs_pair_add_nr_split | 0.36% | 738,950,972 | >=12,738,732 | <=58.0 |
| fs_call_scalar1 | 0.34% | 713,039,747 | >=5,950,601 | <=119.8 |
| fs_lazy_box | 0.34% | 702,673,387 | >=17,760,138 | <=39.6 |
| fs_typedarray_get_f64_fast | 0.34% | 693,058,805 | >=5,227,582 | <=132.6 |
| fs_pair_local_box | 0.33% | 690,408,127 | >=12,513,460 | <=55.2 |
| fs_call_scalar3 | 0.33% | 687,154,925 | >=1,365,859 | <=503.1 |
| fs_bitwise | 0.33% | 680,463,861 | >=3,786,053 | <=179.7 |
| ToNumber | 0.30% | 630,650,484 | >=12,612,807 | <=50.0 |
| fs_call_scalar | 0.30% | 623,034,745 | >=32,320,890 | <=19.3 |
| fs_bit_and | 0.29% | 608,128,287 | >=8,577,725 | <=70.9 |
| fs_pair_add_lr_split | 0.29% | 591,301,862 | >=10,044,758 | <=58.9 |
| ToNumeric | 0.29% | 590,383,224 | >=12,209,064 | <=48.4 |
| sub | 0.23% | 480,230,492 | >=5,080,452 | <=94.5 |
| is_primitive | 0.23% | 479,276,161 | >=12,803,389 | <=37.4 |
| is_false | 0.22% | 446,540,612 | >=7,413,953 | <=60.2 |
| fs_read_named_property_miss | 0.21% | 433,089,505 | >=7,087,252 | <=61.1 |
| fs_new_literal | 0.19% | 389,867,785 | >=970,967 | <=401.5 |
| fs_pair_less_than_ne_value | 0.18% | 370,836,376 | >=3,797,952 | <=97.6 |
| fs_scalar_function_call | 0.18% | 364,952,071 | >=456,956 | <=798.7 |

## Validation, memory and remaining costs

Final library: 473 passed, 22 ignored. Focused modules pass in default/unoptimized modes. Fresh-cache encode-checked threshold-2 corpus: 16 variants; independent-inf corpus: 16 variants, zero regressions. All 20 release outputs match main.
Initial ignored-probe filter error caused nine missing-input failures; exact reruns pass. Initial hole trial hit legacy-EH formatting; corrected nops pass. No Test262 runner invoked.
Rejected typed-first unboxed stores: aggregate -0.281%, but Navier +2.88%, Crypto +1.45%, Array micros +1.05–1.27%.
Cold units/ready runtime, five alternating reps on CPU 28; private dirty peaks sampled every 2 ms (approximate):

| Metric | Frozen main | Release |
| --- | ---: | ---: |
| Page instructions G | 1.149 | 1.153 |
| Page faults | 11329.000 | 11290.000 |
| Page peak RSS MiB | 64.582 | 66.480 |
| Page private dirty MiB | 41.059 | 41.098 |
| Cold startup instructions M | 101.179 | 101.731 |
Warm startup (seven reps): 26.231→26.327M instructions; faults 1103→1089; min RSS 20.14→22.45 MiB. RSS differences under 3 MiB are host noise; no memory win established. Fixed runtime and backing allocations remain unchanged.
Bowser base: 0.933292→0.933476G (+0.020%); faults 9295→9188. Bowser typescript: 1.351163→1.351296G (+0.010%); faults 14812→14930.

## QuickJS-NG comparison

| Workload | Wall s (F / Q) | Peak MiB (F / Q) | Faults (F / Q) |
| --- | ---: | ---: | ---: |
| prepare print(0) | 0.012 / 0.002 | 32.8 / 3.5 | 1,508 / 256 |
| prepare base.js | 0.124 / 0.162 | 62.4 / 35.0 | 9,851 / 8,630 |
| prepare typescript.js | 0.199 / 0.243 | 80.4 / 66.3 | 17,234 / 16,664 |
| page (prepare + run) | 0.164 / 0.175 | 65.1 / 35.0 | 11,419 / 8,680 |

Zoo warm default, three alternating reps; medians. Wall scores remain load-sensitive.

| Score | Ferroscript | QuickJS-NG | Ratio |
| --- | ---: | ---: | ---: |
| Richards | 2,014 | 1,173 | 1.72x |
| DeltaBlue | 1,565 | 887 | 1.76x |
| Crypto | 2,688 | 1,174 | 2.29x |
| RayTrace | 4,075 | 2,443 | 1.67x |
| EarleyBoyer | 2,939 | 1,484 | 1.98x |
| RegExp | 697 | 403 | 1.73x |
| Splay | 4,718 | 2,849 | 1.66x |
| SplayLatency | 4,355 | 5,151 | 0.85x |
| NavierStokes | 5,420 | 1,845 | 2.94x |
| PdfJS | 7,390 | 5,037 | 1.47x |
| Mandreel | 1,113 | 940 | 1.18x |
| MandreelLatency | 7,913 | 5,564 | 1.42x |
| Gameboy | 5,983 | 3,245 | 1.84x |
| CodeLoad | 293 | 7,007 | 0.04x |
| Box2D | 4,478 | 4,240 | 1.06x |
| zlib | 2,347 | 2,145 | 1.09x |
| Typescript | 22,248 | 12,603 | 1.77x |

Next: generated int32/boxed indexed reads still dominate; reduce Wasmtime null/i31/type-table brand checks in a separate lane. Diagnostic counters need shared-buffer services and dynamic-unit instrumentation; call counts remain incomplete. RSS remains behind QuickJS; timed deficits: SplayLatency, CodeLoad.
