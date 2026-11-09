# Runtime performance lane

Four helper changes reduce the native release matrix **279.506 -> 275.244G instructions (-1.52%)**.
All six instruction-gate workloads improve; native text falls 49,152 bytes (-0.57%),
8,638,464 -> 8,589,312. Raw runtime Wasm falls 72 bytes. No RSS win is established.

| Commit | Change | Measured evidence |
| --- | --- | --- |
| 6cf7fc44 | signed saturation for the 0..255 Number pool index | helper 420 -> 373 native bytes |
| 8cea1e05 | scope identity before global null guards | repeated Mandreel -1.57%; helper 389 -> 361 bytes |
| 81645693 | skip ToInt32 of numeric OR’s zero RHS | repeated zlib -0.23%; no extra native text pages |
| 590ab844 | use IEEE ordering after the NaN check | helper 288 -> 87 native bytes |

## Reproduction

`scripts/runtime-loop.sh --label NAME`: build runtime-loop, precompile native CLI runtime, prime units untimed, measure fixed work.
`agent-cargo.sh rustc` retains build slots/limits; the protected wrapper pins `build` to test262. Compiler environment unchanged.
Cold build 3m52s; helper rebuilds 62–103s; final matrices about one minute (shared host).
CPUs 20–29: parallel perf stat instructions:u, 997-Hz sampling with actual periods,
eight-page buffers and local perf maps. Native inspection is read-only.
Runtime, 20 unit Wasm files and 38 unit native text sections match release byte for byte.
Main 9ac4339f predates precompile and uses a priming run.
`target/runtime-loop-work/native-{before,final}/` retain CLIs/packages/counters/profiles; superseded caches were pruned.

## Top 50 runtime helpers (native final)

Self instructions below are sampling estimates; share is of guest instructions. Sampling
does not provide calls or instructions/call: those remain N/A and need instrumentation.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_typedarray_get_f64_fast | 7.61% | 18,831,220,916 | N/A | N/A |
| fs_bit_or | 5.02% | 12,421,635,895 | N/A | N/A |
| get_variable | 4.62% | 11,437,134,227 | N/A | N/A |
| fs_get_numeric_index | 4.62% | 11,427,006,588 | N/A | N/A |
| fs_element_split_index | 4.23% | 10,469,437,932 | N/A | N/A |
| fs_typedarray_set_f64_fast | 2.50% | 6,189,252,682 | N/A | N/A |
| fs_box_number | 2.39% | 5,904,473,506 | N/A | N/A |
| fs_read_named_property_at | 2.36% | 5,829,214,726 | N/A | N/A |
| get_property_or_array_value | 2.24% | 5,535,390,951 | N/A | N/A |
| fs_call_scalar_split | 2.17% | 5,375,244,516 | N/A | N/A |
| cast_ref_to_i32_bool | 2.11% | 5,215,823,783 | N/A | N/A |
| fs_set_numeric_index | 1.94% | 4,789,055,019 | N/A | N/A |
| fs_set_numeric_number | 1.49% | 3,686,581,917 | N/A | N/A |
| fs_pair_add_ns_split | 1.23% | 3,035,236,142 | N/A | N/A |
| add | 1.10% | 2,728,430,786 | N/A | N/A |
| set_property_value_at | 0.92% | 2,277,884,622 | N/A | N/A |
| fs_pair_add_rn_split | 0.79% | 1,966,200,429 | N/A | N/A |
| fs_pair_add_ln_split | 0.75% | 1,849,412,854 | N/A | N/A |
| fs_lazy_value | 0.74% | 1,830,494,881 | N/A | N/A |
| is_null_or_undefined | 0.63% | 1,549,481,503 | N/A | N/A |
| fs_bit_shl | 0.57% | 1,400,560,209 | N/A | N/A |
| fs_read_method_at | 0.54% | 1,334,353,642 | N/A | N/A |
| fs_string_write | 0.51% | 1,273,720,906 | N/A | N/A |
| fs_property_split_at | 0.44% | 1,076,630,803 | N/A | N/A |
| fs_call_scalar0 | 0.41% | 1,015,580,288 | N/A | N/A |
| loose_equal | 0.40% | 978,307,860 | N/A | N/A |
| set_property_value_miss | 0.38% | 944,359,135 | N/A | N/A |
| fs_bit_ushr | 0.36% | 894,132,205 | N/A | N/A |
| set_property_or_array_value | 0.36% | 891,846,783 | N/A | N/A |
| fs_read_named_property_miss | 0.34% | 830,417,866 | N/A | N/A |
| fs_lazy_box | 0.32% | 790,777,651 | N/A | N/A |
| sub | 0.32% | 790,712,355 | N/A | N/A |
| IsLessThan | 0.31% | 763,218,794 | N/A | N/A |
| fs_pair_local_box | 0.28% | 692,548,385 | N/A | N/A |
| fs_bitwise | 0.27% | 672,830,774 | N/A | N/A |
| fs_bit_and | 0.26% | 654,135,370 | N/A | N/A |
| ToPrimitive | 0.26% | 650,315,648 | N/A | N/A |
| fs_pair_add_rr_split | 0.26% | 634,455,957 | N/A | N/A |
| fs_call_scalar3 | 0.25% | 614,433,645 | N/A | N/A |
| fs_call_scalar1 | 0.24% | 585,750,679 | N/A | N/A |
| ToNumber | 0.22% | 556,560,334 | N/A | N/A |
| fs_pair_less_than_ne_value | 0.21% | 515,139,632 | N/A | N/A |
| fs_call_scalar | 0.21% | 515,133,041 | N/A | N/A |
| fs_call_scalar2 | 0.19% | 479,945,532 | N/A | N/A |
| fs_is_uint8array | 0.19% | 476,471,901 | N/A | N/A |
| fs_pair_mul_sn_value | 0.18% | 440,802,919 | N/A | N/A |
| is_false | 0.17% | 411,799,806 | N/A | N/A |
| fs_get_property_value_walk | 0.16% | 404,697,791 | N/A | N/A |
| ToNumeric | 0.15% | 382,247,199 | N/A | N/A |
| fs_compact_append | 0.15% | 381,923,202 | N/A | N/A |

## Fixed-work matrix

Whole-process instructions, runtime/units primed; Before -> Final isolates this batch.
Main includes other integrated changes. PLB inputs: 10/10000/100.

| Workload | Before G | Final G | Change | Main 9ac G |
| --- | ---: | ---: | ---: | ---: |
| box2d | 1.9582 | 1.9405 | -0.91% | 2.0382 |
| code-load | 5.2280 | 5.2283 | +0.01% | 5.4682 |
| crypto | 1.1648 | 1.1469 | -1.54% | 1.2425 |
| deltablue | 1.4804 | 1.4762 | -0.28% | 1.4908 |
| earley-boyer | 1.1609 | 1.1500 | -0.94% | 1.1711 |
| gbemu | 9.7901 | 9.6795 | -1.13% | 10.1140 |
| mandreel | 63.3703 | 61.4328 | -3.06% | 66.9875 |
| navier-stokes | 2.1538 | 2.1367 | -0.79% | 2.2450 |
| pdfjs | 3.7982 | 3.7584 | -1.05% | 3.8936 |
| raytrace | 1.5352 | 1.5277 | -0.48% | 1.5762 |
| regexp | 4.4545 | 4.4456 | -0.20% | 4.4444 |
| richards | 1.2211 | 1.2165 | -0.38% | 1.2903 |
| splay | 4.3859 | 4.3793 | -0.15% | 4.2929 |
| typescript | 17.6761 | 17.6154 | -0.34% | 17.6907 |
| zlib | 158.6891 | 156.6891 | -1.26% | 195.4364 |
| plb-binarytrees | 0.2273 | 0.2256 | -0.73% | 0.2486 |
| plb-nbody | 0.4514 | 0.4450 | -1.42% | 0.5071 |
| plb-spectral-norm | 0.3900 | 0.3851 | -1.24% | 0.7600 |
| page | 0.3443 | 0.3390 | -1.53% | 0.2702 |
| startup | 0.0263 | 0.0263 | +0.05% | 0.0372 |

## Zoo scores (three-run medians; higher is better)

Original harness, warm units, exact QuickJS-NG; CPU 15 under both locks on the shared host.
Current head-to-head scores, not isolated speedups.

| Score | Ferroscript | QuickJS-NG | F/Q |
| --- | ---: | ---: | ---: |
| Richards | 2,051 | 1,206 | 1.70 |
| DeltaBlue | 2,036 | 1,175 | 1.73 |
| Crypto | 2,565 | 1,184 | 2.17 |
| RayTrace | 2,735 | 1,471 | 1.86 |
| EarleyBoyer | 6,285 | 2,483 | 2.53 |
| RegExp | 874 | 409 | 2.14 |
| Splay | 4,921 | 2,966 | 1.66 |
| SplayLatency | 3,744 | 9,959 | 0.38 |
| NavierStokes | 5,378 | 1,785 | 3.01 |
| PdfJS | 6,437 | 5,215 | 1.23 |
| Mandreel | 1,089 | 999 | 1.09 |
| MandreelLatency | 8,435 | 6,147 | 1.37 |
| Gameboy | 8,453 | 8,319 | 1.02 |
| CodeLoad | 393 | 23,090 | 0.02 |
| Box2D | 6,014 | 5,374 | 1.12 |
| zlib | 2,001 | 2,279 | 0.88 |
| Typescript | 27,474 | 15,472 | 1.78 |

All 14 default/unoptimized JS cases and both 14-case encode-checked corpora pass.
Threshold-2: 134 entries, 34 compilations; independent threshold-inf: zero regressions. agents.py check passes.
An initial misplaced filter selected ignored probes (9 missing-input failures); focused reruns pass. No Test262 runner was invoked.
Cold page: 1.155004 -> 1.154557G instructions (-0.039%); final 165 ms median on locked CPU 14.
Page faults 11,307 -> 11,284; sampled private peaks 66.2 -> 66.3 MiB (2ms). No memory win.
Default CLI vs QJS: 65.0/35.0 MiB, 11,377/8,678 faults, 171/192 ms (shared host).
Bowser preparation vs main probe 8b7618cf: base 0.8620 -> 0.8649G, TS 1.2718 -> 1.2765G
(+0.33%/+0.37%; includes other source changes). Warm startup instructions stay within 0.06%.
No new allocations/copies/caches/roots, ABI or retained capacity. Immutable boxes, signed
zero, coercion order, getters, BigInts and general fallbacks are covered.
Operand reuse needs hints-v2’s numeric return-contract work; its prototype was discarded.
Typed-array/direct-call and hinted-read hotspots stay with their owners; CodeLoad stays with zoo-perf.
Next: call-count instrumentation, Number reuse with a proved return contract, and Splay GC/latency.
The fixed-memory gap remains; reducing 49 KiB of code did not measurably change RSS.
