# Runtime arrays lane

Session baseline c3e49f59. Ready runtime/unit caches; fixed work on CPUs 20–29, perf stat instructions:u.
Main CLI SHA 7093ff1356d68339; current release is this worktree’s target/release/ferroscript.

## Stable changes

| Change | Before G | After G | Lane-only change | Native helper bytes |
| --- | ---: | ---: | ---: | --- |
| 5c1eade6 boxed numeric stores | 257.869915 | 257.489862 | -0.147% | 2,080→1,796 |
| c15b285d inline large boxed typed reads | 257.489862 | 256.276906 | -0.471% | 2,520→3,168 |
| 87c41f11 reject frozen numeric cells before boxing | 256.276906 | 256.280482 | +0.001% | 1,796→1,936 |

Length follow-up: 256.280482→256.275374G (-0.002%); Gameboy -0.069%; helper 665→600 bytes, no idiv.
Tracking-length micro -0.555%; 467 library + six JS cases pass. Release tables below predate this last change.
Total lane-only loop change: **-0.616%**. Earlier Array/typed wins remain.
Release vs frozen main: 265.814629→254.459002G (-4.272%), including earlier/integrator changes.
Three-rep micros, CPU 26: mixed boxed stores -2.762%; large Float32 boxed reads -1.498%;
small Float32 boxed reads +0.447% from the added guard. General typed/helper fallbacks remain.
Frozen 262,144-cell numeric Array: 409.733→362.495M instructions (-11.53%); faults 3,566→2,794 (-21.65%).
Reverse-order repeat: 409.721→362.483M; faults 3,572→2,799. Avoids boxed backing + up to N Number boxes.
Peak RSS gap was 4.35 MiB initially, 1.78 MiB on repeat: no stable >3 MiB resident-memory claim.

## Fixed-work matrix

| Workload | Main release G | Current release G | Lane-only loop change |
| --- | ---: | ---: | ---: |
| box2d | 1.9402 | 1.9370 | -0.003% |
| code-load | 5.3283 | 5.3305 | -0.003% |
| crypto | 1.1446 | 1.1144 | +0.006% |
| deltablue | 1.4758 | 1.4756 | -0.011% |
| earley-boyer | 1.1494 | 1.1486 | +0.009% |
| gbemu | 9.6591 | 9.5308 | +0.059% |
| mandreel | 61.0618 | 59.1860 | -1.094% |
| navier-stokes | 2.1365 | 2.0067 | -0.131% |
| pdfjs | 3.7484 | 3.7301 | -0.030% |
| raytrace | 1.5275 | 1.5270 | +0.006% |
| regexp | 4.4433 | 4.4385 | +0.016% |
| richards | 1.2152 | 1.2147 | -0.037% |
| splay | 4.0157 | 4.0156 | +0.000% |
| typescript | 17.6046 | 17.5965 | -0.020% |
| zlib | 148.0177 | 138.8708 | -0.662% |
| plb-binarytrees | 0.1728 | 0.1728 | +0.006% |
| plb-nbody | 0.4191 | 0.4180 | +0.071% |
| plb-spectral-norm | 0.3849 | 0.3785 | -0.007% |
| page | 0.3434 | 0.3407 | -0.031% |
| startup | 0.0261 | 0.0261 | -0.030% |

## Current top 50

Sampled self estimates; calls and instructions/call N/A. Exact totals above use perf stat.
Artifacts: target/runtime-loop-work/arrays-frozen-reject2/ and arrays-session3-release/.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_element_int32_index | 10.37% | 23,489,730,624 |
| fs_get_numeric_index | 8.32% | 18,852,794,651 |
| get_variable | 4.91% | 11,130,243,275 |
| fs_bit_or | 3.90% | 8,826,098,742 |
| fs_read_named_property_at | 3.03% | 6,853,681,625 |
| get_property_or_array_value | 2.97% | 6,739,326,532 |
| fs_box_number | 2.91% | 6,589,300,826 |
| fs_typedarray_set_f64_fast | 2.89% | 6,557,777,666 |
| fs_set_numeric_number | 2.38% | 5,382,006,867 |
| fs_set_numeric_index | 2.05% | 4,636,932,561 |
| fs_call_scalar_split | 1.97% | 4,458,918,801 |
| fs_element_split_index | 1.73% | 3,929,842,817 |
| add | 1.73% | 3,919,494,420 |
| fs_typedarray_get_f64_fast | 1.64% | 3,707,569,914 |
| cast_ref_to_i32_bool | 1.16% | 2,627,822,370 |
| set_property_value_at | 0.95% | 2,141,434,529 |
| fs_pair_add_rn_split | 0.84% | 1,894,505,728 |
| fs_bit_shl | 0.70% | 1,594,999,161 |
| fs_lazy_value | 0.69% | 1,552,146,885 |
| fs_bit_ushr | 0.64% | 1,457,843,936 |
| fs_read_method_at | 0.61% | 1,392,934,025 |
| fs_property_split_at | 0.52% | 1,185,568,896 |
| fs_call_scalar0 | 0.48% | 1,089,720,344 |
| set_property_or_array_value | 0.45% | 1,024,258,842 |
| IsLessThan | 0.44% | 998,944,381 |
| fs_string_write | 0.40% | 914,493,414 |
| is_null_or_undefined | 0.40% | 907,514,696 |
| fs_pair_local_box | 0.39% | 890,019,326 |
| loose_equal | 0.39% | 883,842,074 |
| set_property_value_miss | 0.38% | 857,640,433 |
| fs_pair_add_ns_split | 0.37% | 842,703,434 |
| fs_is_uint8array | 0.35% | 786,975,750 |
| fs_pair_add_ln_split | 0.34% | 781,300,139 |
| fs_bit_and | 0.34% | 779,917,252 |
| fs_pair_add_rr_split | 0.34% | 770,505,762 |
| fs_call_scalar1 | 0.34% | 769,840,177 |
| fs_read_named_property_miss | 0.32% | 719,413,762 |
| fs_lazy_box | 0.31% | 706,423,871 |
| ToPrimitive | 0.28% | 637,204,329 |
| fs_call_scalar3 | 0.24% | 546,015,818 |
| fs_call_scalar | 0.22% | 496,144,367 |
| ToNumber | 0.20% | 446,836,745 |
| is_primitive | 0.20% | 442,844,210 |
| sub | 0.18% | 406,906,550 |
| fs_pair_add_lr_split | 0.17% | 393,220,039 |
| ToNumeric | 0.17% | 380,367,866 |
| fs_pair_add_se_split | 0.16% | 366,823,004 |
| fs_bitwise | 0.16% | 365,950,485 |
| strict_equal | 0.15% | 339,232,777 |
| fs_pair_add_nr_split | 0.14% | 318,605,251 |

## Validation and memory

Library: 467 passed, 22 ignored. Whole modules default/unoptimized: 12 store + 10 read cases pass;
expanded store rerun queued. Independent encode-checked inf corpus: 10 cases, zero failures; threshold-2 read corpus queued.
Earlier store corpora: six threshold-2 + six independent cases pass. No Test262 suite execution.
All 9 distributed and 44 release private-cache native code objects match loop code. Core .text stays 8,605,696 bytes;
core cwasm stays 12,281,752 bytes; Wasm +261 bytes. No new guest allocations/copies/caches/roots/layouts on ordinary paths.
Cold-unit page, five reps: main→release 343.576→340.727M instructions; faults 11,258→11,331;
minimum peak 62.68→61.70 MiB; median private dirty 40.69→40.79 MiB. No page memory improvement established.
Shared-engine startup fixture: 26.106→26.101M instructions; faults 2,827→2,844; peak 39.87→40.85 MiB;
median private dirty 12.98→12.91 MiB. Total private memory varies with concurrent file mappings.
Bowser preparation and fresh Zoo scores are running. Ownership check passes.

## Prior session Zoo scores (not rerun yet)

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




Next: fused int32/typed storage dispatch and typed brand checks. Boxing/conversion belongs to runtime-perf.
