# Runtime arrays lane

Baseline 93c58ece; release CLI eadc6a5d8ad444a4; frozen main CLI 7093ff1356d68339.
Artifacts: target/runtime-loop-work/arrays-s6-* and target/arrays-s6-*. Ready runtimes/units; equivalent 5ab9f CLI profiles/Zoo.
Fixed work: CPUs 20–29, instructions:u primary. Wall samples: locked CPU 14, shared host.

## Accepted changes

| Commit | Change | Before G | After G | Isolated effect |
| --- | --- | ---: | ---: | ---: |
| 4adaada1 | typed-first int32 reads; split reads Array-first | 244.481554 | 240.243458 | -1.734% |
| dd2d22cc | direct boxed Number stores into populated numeric Arrays | 240.243458 | 240.240092 | -0.001% |

a33bb234/b89843de remove two host Strings and reserve one output buffer; native code is identical. Cold-page repeat +0.015% (flat).
Lane-only **-1.735%**. Release vs frozen main **-10.926%**, including inherited work.
All 20 outputs match. Loop/release native text matches 9 packaged images and all 44 release cached objects.
No new guest allocations/copies/caches or persistent roots/layouts; no RSS win claimed. Core Wasm +82 bytes; text/cwasm unchanged.
Micros, three reps: boxed Array stores -2.65% (8 cells), -2.63% (4,096); typed controls flat.
Int32 read micro: large Uint8Array -1.44%; ordinary Array +1.61%. Split Array reads -0.17%.
Rejected: small-GC byte int32 fusion (micro -8.49%, matrix +0.18%); all typed-first reads (Navier +5.67%).

## Fixed-work matrix

| Workload | Before loop G | After loop G | Isolated | Release G | vs frozen main |
| --- | ---: | ---: | ---: | ---: | ---: |
| box2d | 1.954816 | 1.954178 | -0.033% | 1.915552 | -1.273% |
| code-load | 5.771135 | 5.770897 | -0.004% | 5.327078 | -0.024% |
| crypto | 1.099155 | 1.098950 | -0.019% | 1.095532 | -4.290% |
| deltablue | 1.459266 | 1.459268 | +0.000% | 1.454331 | -1.455% |
| earley-boyer | 1.216394 | 1.216392 | -0.000% | 1.123882 | -2.217% |
| gbemu | 9.389414 | 9.385883 | -0.038% | 9.283360 | -3.890% |
| mandreel | 53.027219 | 53.027149 | -0.000% | 52.985027 | -13.227% |
| navier-stokes | 1.984542 | 1.956841 | -1.396% | 1.957254 | -8.391% |
| pdfjs | 3.923830 | 3.923319 | -0.013% | 3.621948 | -3.374% |
| raytrace | 1.488298 | 1.488286 | -0.001% | 1.486446 | -2.687% |
| regexp | 4.413546 | 4.413559 | +0.000% | 4.392468 | -1.144% |
| richards | 1.204140 | 1.202918 | -0.101% | 1.200260 | -1.227% |
| splay | 4.789012 | 4.790144 | +0.024% | 3.935945 | -1.985% |
| typescript | 18.445495 | 18.445344 | -0.001% | 17.544822 | -0.340% |
| zlib | 132.873833 | 128.666226 | -3.167% | 128.125317 | -13.439% |
| plb-binarytrees | 0.173800 | 0.173807 | +0.004% | 0.170855 | -1.140% |
| plb-nbody | 0.414099 | 0.414109 | +0.002% | 0.413142 | -1.417% |
| plb-spectral-norm | 0.375632 | 0.374835 | -0.212% | 0.373676 | -2.924% |
| page | 0.451070 | 0.451142 | +0.016% | 0.338229 | -1.518% |
| startup | 0.026856 | 0.026845 | -0.040% | 0.026169 | +0.381% |

## Top 50 runtime helpers

Self-instruction estimates/share of guest samples; clones included, program bodies excluded. Calls/instructions per call unavailable.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_get_numeric_index | 8.31% | 17,361,997,959 |
| fs_element_int32_index | 7.86% | 16,435,482,412 |
| get_variable | 4.38% | 9,147,010,361 |
| fs_box_number | 3.72% | 7,771,217,370 |
| get_property_or_array_value | 3.40% | 7,107,502,359 |
| fs_bit_or | 3.28% | 6,857,783,762 |
| fs_set_numeric_number | 3.11% | 6,505,020,690 |
| fs_set_numeric_index | 3.10% | 6,471,228,817 |
| fs_read_named_property_at | 3.06% | 6,394,229,327 |
| fs_local_fs_unboxed_fs_bit_or_6 | 2.12% | 4,441,354,931 |
| add | 1.78% | 3,727,406,699 |
| fs_element_split_index | 1.77% | 3,694,662,363 |
| set_property_value_at | 1.18% | 2,471,264,768 |
| cast_ref_to_i32_bool | 1.15% | 2,409,040,471 |
| fs_pair_add_ns_split | 0.87% | 1,819,917,368 |
| fs_pair_add_rn_split | 0.85% | 1,784,569,384 |
| fs_read_method_at | 0.84% | 1,747,967,584 |
| fs_call_scalar1_split | 0.80% | 1,677,357,347 |
| fs_local_fs_unboxed_fs_bit_or_2 | 0.80% | 1,674,069,954 |
| fs_local_fs_unboxed_fs_bit_shr_2 | 0.74% | 1,556,680,797 |
| fs_lazy_value | 0.73% | 1,520,489,760 |
| fs_local_fs_unboxed_fs_bit_shr_6 | 0.71% | 1,491,937,147 |
| fs_bit_shl | 0.62% | 1,305,497,837 |
| fs_property_split_at | 0.62% | 1,302,310,972 |
| fs_local_fs_unboxed_sub_2 | 0.59% | 1,229,232,818 |
| is_null_or_undefined | 0.56% | 1,174,264,365 |
| fs_local_fs_unboxed_fs_bit_and_2 | 0.55% | 1,142,690,789 |
| fs_local_fs_unboxed_fs_bit_shl_2 | 0.54% | 1,123,783,978 |
| set_property_or_array_value | 0.51% | 1,061,551,319 |
| loose_equal | 0.49% | 1,021,117,776 |
| fs_string_write | 0.48% | 998,794,737 |
| fs_bit_ushr | 0.48% | 995,423,643 |
| fs_pair_add_rr_split | 0.44% | 914,821,230 |
| set_property_value_miss | 0.43% | 891,644,815 |
| fs_pair_local_box | 0.41% | 851,699,540 |
| fs_lazy_box | 0.39% | 823,322,515 |
| IsLessThan | 0.36% | 757,873,444 |
| fs_call_scalar0 | 0.36% | 743,751,630 |
| fs_pair_add_ln_split | 0.35% | 738,584,163 |
| fs_local_fs_unboxed_fs_bit_and_6 | 0.33% | 680,386,785 |
| fs_pair_add_nr_split | 0.32% | 672,400,619 |
| fs_read_named_property_miss | 0.32% | 662,771,415 |
| fs_call_scalar1 | 0.31% | 638,051,062 |
| fs_local_fs_unboxed_fs_bit_xor_1 | 0.29% | 607,370,946 |
| fs_local_fs_unboxed_fs_bit_and_9 | 0.29% | 603,474,931 |
| ToNumber | 0.28% | 593,961,426 |
| fs_bit_and | 0.28% | 581,512,091 |
| fs_local_fs_unboxed_fs_bit_shl_6 | 0.27% | 571,224,066 |
| ToPrimitive | 0.27% | 563,217,631 |
| sub | 0.26% | 546,039,143 |

## Validation and memory

Library: 469 passed, 22 ignored. Final default/unoptimized modules: 20 passed. agents/diff checks pass.
Encode-checked threshold-2 and independent-inf corpora: 14 cases each, zero failures/regressions. No Test262.
Isolated loop cold page: 1.276523→1.271546G; faults 11,537→11,479; min RSS 66.17→66.73 MiB.
Release vs main cold page: 1.154011→1.149191G; faults 11,305→11,276; min RSS 64.94→65.58 MiB.
Median page private dirty: 40.98→40.76 MiB. Cold startup: 101.044→101.560M; faults 2,835→2,821.
Warm loop startup, seven reps: baseline/final 15.43/15.57 MiB min; faults 1,186/1,188.
Release warm startup initially 20.3 MiB (21.4 with THP disabled), main 14.7; extra RSS is clean runtime mappings.
A 4-KiB copy of six byte-identical native files reduces release to 16.2 MiB / 1,133 faults with THP disabled.
Smaps hold controls show equal ~2.05 MiB anonymous RSS; original release mapped 6 MiB FilePmdMapped.
Bowser prep, three reps: base 0.933260→0.933229G / 9,197→9,177 faults; TS 1.351486→1.351067G / 14,921→14,904 faults.
Next: cheaper small-GC fallback guards; native null/i31/type-table brand checks need their own Wasmtime lane.

## Timed comparisons

Locked CPU 14, shared host. Wall ranges span two three-run medians; other columns show final RSS minima/fault medians.

| Workload | Wall s (F / Q) | Peak MiB (F / Q) | Faults (F / Q) |
| --- | ---: | ---: | ---: |
| prepare print(0) | 0.016 / 0.003 | 26.5 / 3.5 | 1,646 / 259 |
| prepare base.js | 0.137–0.151 / 0.165–0.173 | 55.8 / 34.9 | 10,012 / 8,630 |
| prepare typescript.js | 0.237–0.252 / 0.254–0.323 | 77.8 / 66.2 | 17,251 / 16,665 |
| page (prepare + run) | 0.154–0.230 / 0.165–0.189 | 65.7 / 35.1 | 11,374 / 8,679 |

Zoo default warm vs QuickJS-NG; complete=True. Higher is better.

| Score | Ferroscript | QuickJS-NG | Ratio |
| --- | ---: | ---: | ---: |
| Richards | 2,077 | 1,183 | 1.76× |
| DeltaBlue | 1,896 | 930 | 2.04× |
| Crypto | 2,583 | 1,176 | 2.20× |
| RayTrace | 3,308 | 998 | 3.31× |
| EarleyBoyer | 6,164 | 1,514 | 4.07× |
| RegExp | 837 | 387 | 2.16× |
| Splay | 5,876 | 3,037 | 1.93× |
| SplayLatency | 5,236 | 7,613 | 0.69× |
| NavierStokes | 5,545 | 1,836 | 3.02× |
| PdfJS | 7,692 | 5,320 | 1.45× |
| Mandreel | 1,233 | 965 | 1.28× |
| MandreelLatency | 9,424 | 5,797 | 1.63× |
| Gameboy | 8,158 | 8,110 | 1.01× |
| CodeLoad | 372 | 20,646 | 0.02× |
| Box2D | 5,632 | 5,092 | 1.11× |
| zlib | 1,843 | 2,244 | 0.82× |
| Typescript | 24,497 | 13,697 | 1.79× |
