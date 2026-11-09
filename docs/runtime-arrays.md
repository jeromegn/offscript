# Runtime arrays lane

Merged-before→current isolates this session; 9ac4339f is historical. Six earlier Array optimizations remain.
Agent-cargo builds; runtime/unit priming untimed; parallel fixed work on CPUs 20–29; perf stat instructions.

## Changes

| Commit / change | Before G | After G | Isolated change | Native evidence |
| --- | ---: | ---: | ---: | --- |
| 8a1ede65 fused int32 casts/indices | 267.019425 | 264.939894 | -0.779% | 2,200→1,584 bytes |
| 911261d2 boxed numeric reads | 264.939894 | 264.808259 | -0.050% | 3,544→2,608 bytes |
| fbeb957a signed integer-view index | 264.808259 | 262.734047 | -0.783% | 1,584→1,536 bytes |
| 3b36ae7b inline large linear stores | 262.734047 | 261.723806 | -0.385% | 1,184→2,984 bytes |

Total: **-1.983%**. Merge 7a1d4421 preserved split and trunk fused int32 reads.
Fallbacks retain holes/prototypes, mapped arguments/coercions, BigInt errors, tracking/shared/detached views, NaN, -0 and modulo.

## Fixed-work matrix

| Workload | Frozen main G | Merged before G | Current G | Isolated change |
| --- | ---: | ---: | ---: | ---: |
| box2d | 2.0382 | 1.9665 | 1.9644 | -0.108% |
| code-load | 5.4686 | 5.7522 | 5.7648 | +0.218% |
| crypto | 1.2421 | 1.1355 | 1.1353 | -0.012% |
| deltablue | 1.4908 | 1.4818 | 1.4818 | -0.002% |
| earley-boyer | 1.1711 | 1.1683 | 1.1675 | -0.069% |
| gbemu | 10.1140 | 9.6576 | 9.6494 | -0.085% |
| mandreel | 66.9875 | 61.8774 | 61.6759 | -0.326% |
| navier-stokes | 2.2450 | 2.0285 | 2.0271 | -0.067% |
| pdfjs | 3.8936 | 3.9680 | 3.9625 | -0.140% |
| raytrace | 1.5762 | 1.5371 | 1.5367 | -0.027% |
| regexp | 4.4444 | 4.4663 | 4.4609 | -0.122% |
| richards | 1.2903 | 1.2215 | 1.2215 | -0.000% |
| splay | 4.2929 | 4.0241 | 4.0240 | -0.000% |
| typescript | 17.6907 | 17.7470 | 17.7432 | -0.021% |
| zlib | 195.4591 | 147.5369 | 142.4537 | -3.445% |
| plb-binarytrees | 0.2485 | 0.1753 | 0.1753 | +0.002% |
| plb-nbody | 0.5071 | 0.4257 | 0.4244 | -0.320% |
| plb-spectral-norm | 0.7600 | 0.3845 | 0.3845 | -0.001% |
| page | 0.2702 | 0.4384 | 0.4443 | +1.331% |
| startup | 0.0372 | 0.0267 | 0.0267 | -0.025% |

## Current top 50

Sampled self estimates; calls/instructions per call N/A. Artifacts: target/runtime-loop-work/arrays-linear-store/.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_get_numeric_index | 6.95% | 16,142,183,680 |
| get_variable | 4.66% | 10,818,387,977 |
| fs_bit_or | 4.44% | 10,300,716,816 |
| fs_typedarray_get_f64_fast | 4.27% | 9,908,043,916 |
| get_property_or_array_value | 3.23% | 7,505,901,722 |
| fs_read_named_property_at | 2.93% | 6,804,552,834 |
| fs_box_number | 2.90% | 6,738,268,365 |
| fs_typedarray_set_f64_fast | 2.48% | 5,768,243,819 |
| fs_set_numeric_index | 2.33% | 5,403,593,375 |
| fs_set_numeric_number | 2.13% | 4,956,743,697 |
| fs_element_split_index | 1.97% | 4,566,013,533 |
| fs_call_scalar_split | 1.87% | 4,338,981,796 |
| add | 1.82% | 4,234,567,284 |
| cast_ref_to_i32_bool | 1.16% | 2,700,892,411 |
| set_property_value_at | 0.95% | 2,210,065,185 |
| fs_pair_add_rn_split | 0.92% | 2,136,107,487 |
| fs_lazy_value | 0.82% | 1,906,097,962 |
| fs_bit_shl | 0.75% | 1,739,461,109 |
| fs_bit_ushr | 0.63% | 1,471,842,161 |
| fs_read_method_at | 0.63% | 1,471,389,604 |
| fs_property_split_at | 0.54% | 1,243,333,455 |
| fs_string_write | 0.53% | 1,241,063,951 |
| set_property_or_array_value | 0.47% | 1,094,572,275 |
| IsLessThan | 0.47% | 1,087,493,505 |
| fs_pair_add_ns_split | 0.46% | 1,057,176,918 |
| fs_call_scalar0 | 0.43% | 987,453,259 |
| fs_is_uint8array | 0.42% | 977,480,286 |
| loose_equal | 0.41% | 945,043,550 |
| fs_pair_local_box | 0.40% | 926,497,988 |
| fs_pair_add_rr_split | 0.38% | 870,844,462 |
| set_property_value_miss | 0.35% | 822,267,143 |
| is_null_or_undefined | 0.33% | 759,204,668 |
| fs_bitwise | 0.32% | 746,210,532 |
| fs_read_named_property_miss | 0.31% | 728,418,742 |
| ToNumeric | 0.30% | 700,510,496 |
| fs_pair_add_ln_split | 0.29% | 675,106,692 |
| fs_bit_and | 0.28% | 657,366,657 |
| ToNumber | 0.28% | 657,112,133 |
| fs_call_scalar1 | 0.28% | 657,103,475 |
| ToPrimitive | 0.28% | 640,369,791 |
| sub | 0.26% | 605,417,759 |
| strict_equal | 0.22% | 509,519,430 |
| fs_call_scalar3 | 0.22% | 506,037,080 |
| is_primitive | 0.21% | 486,194,714 |
| fs_call_scalar | 0.21% | 483,645,676 |
| fs_compact_append | 0.20% | 466,961,027 |
| fs_lazy_box | 0.19% | 432,631,973 |
| fs_pair_add_nr_split | 0.18% | 426,095,718 |
| fs_bit_shr | 0.17% | 397,559,610 |

## Validation and memory

No Test262 invoked. Library: 467 passed, 22 ignored; focused default/unoptimized regressions pass.
Encode-checked threshold-2 and independent-inf corpora: 12 read and 10 store cases each, zero failures.
Release/runtime-loop text matches all 9 runtime/6 unit objects; runtime artifacts remain 15,561,792 bytes; .text 10,997,760 (core 8,654,848).
Six Zoo instruction-gate workloads are unchanged or improve by up to 0.069%.
Micros, 3 reps CPU 26: boxed reads -2.49%; mixed Float32 stores -2.72%; ordinary numeric Array stores -0.001%.
No new allocations/copies/caches/roots or storage layouts. Added store code and fallback revalidation remain.
Main probe SHA prefixes: CLI 7093ff1356d6, preparation c22e9c6cad6c. Three Bowser
preparation reps CPU 28: base 0.933293→0.932454G; TypeScript 1.351124→1.347183G.
Repeated cold page: 338.99→341.16M instructions; startup 26.083→26.091M.
Five-rep repeat: page faults 11,323→11,294; startup 2,856→2,836. RSS page
63.86→65.43 MiB and startup 39.55→41.74 MiB; initial deltas were +3.1/+3.6 MiB.
Private dirty varied across repeats. **No resident-memory improvement established.**
Ready runtime, quiet CPU 15, shared host, three repeats; values Ferro / QuickJS:

| Workload | Wall s | Peak MiB | Process faults |
| --- | ---: | ---: | ---: |
| print(0) preparation | 0.013 / 0.002 | 30.1 / 3.5 | 1,559 / 260 |
| base preparation | 0.116 / 0.152 | 59.9 / 35.0 | 9,932 / 8,629 |
| TypeScript preparation | 0.183 / 0.229 | 81.0 / 66.2 | 16,959 / 16,667 |
| page | 0.150 / 0.162 | 65.8 / 35.1 | 11,362 / 8,677 |

## Zoo scores

Original Octane harness, CPU 15 under both measurement locks, shared host;
ready runtime and primed units, three-run medians. Artifacts: target/arrays-zoo-session2-c15/.

| Score | QuickJS | Default | Default / Q | Tiered | Tiered / Q |
| --- | ---: | ---: | ---: | ---: | ---: |
| Richards | 1130 | 2023 | 1.790 | 1816 | 1.607 |
| DeltaBlue | 1171 | 1982 | 1.693 | 1907 | 1.629 |
| Crypto | 1224 | 2665 | 2.177 | 2587 | 2.114 |
| RayTrace | 2547 | 4099 | 1.609 | 3833 | 1.505 |
| EarleyBoyer | 2833 | 7208 | 2.544 | 6274 | 2.215 |
| RegExp | 413 | 872 | 2.111 | 789 | 1.910 |
| Splay | 3375 | 6078 | 1.801 | 5819 | 1.724 |
| SplayLatency | 9219 | 4565 | 0.495 | 4511 | 0.489 |
| NavierStokes | 1821 | 5639 | 3.097 | 3652 | 2.005 |
| PdfJS | 5483 | 7773 | 1.418 | 4338 | 0.791 |
| Mandreel | 1016 | 1097 | 1.080 | 918 | 0.904 |
| MandreelLatency | 6155 | 8670 | 1.409 | 3089 | 0.502 |
| Gameboy | 8273 | 8280 | 1.001 | 5769 | 0.697 |
| CodeLoad | 22858 | 412 | 0.018 | 4857 | 0.212 |
| Box2D | 5478 | 6081 | 1.110 | 3924 | 0.716 |
| zlib | 2288 | 2012 | 0.879 | 2396 | 1.047 |
| Typescript | 14378 | 25060 | 1.743 | 14452 | 1.005 |
| **Geomean ratio (17)** | | | **1.148** | | **1.053** |

Next: boxed Array stores/typed dispatch; number boxing/conversion belongs to runtime-perf. Ownership check passes.
No broader architectural change is justified by this lane’s evidence.
