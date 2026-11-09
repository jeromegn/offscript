# Runtime performance lane

Four helper changes reduce the native release matrix **279.497 -> 275.243G instructions (-1.52%)**.
All six instruction-gate workloads improve; native text falls 49,152 bytes (-0.57%),
8,638,464 -> 8,589,312. Raw runtime Wasm falls 72 bytes. No RSS win is established.

| Commit | Change | Measured evidence |
| --- | --- | --- |
| 6cf7fc44 | signed saturation for the 0..255 Number pool index | helper 420 -> 373 native bytes |
| 8cea1e05 | scope identity before global null guards | repeated Mandreel -1.57%; helper 389 -> 361 bytes |
| 81645693 | skip ToInt32 of numeric OR’s zero RHS | repeated zlib -0.23%; no extra native text pages |
| 590ab844 | use IEEE ordering after the NaN check | helper 288 -> 87 native bytes |

## Reproduction

`scripts/runtime-loop.sh --label NAME`: build runtime-loop, emit native inspection artifacts, prime the private runtime/unit caches untimed, then measure.
`agent-cargo.sh rustc` retains build slots/limits; the protected wrapper pins `build` to test262. Compiler environment unchanged.
Cold build 3m52s; helper rebuilds 62–103s; final matrices about one minute (shared host).
CPUs 20–29: parallel perf stat instructions:u, 997-Hz sampling with actual periods,
eight-page buffers and local perf maps. Native inspection is read-only.
Runtime, 20 unit Wasm files and 38 unit native text sections match release byte for byte.
Main 53bb104e and both candidates use identical private-cache priming; no distribution environment is enabled.
`target/runtime-loop-work/private-{before,final}/` hold final counters; native-* hold code artifacts. Superseded caches were pruned.

## Top 50 runtime helpers (native final)

Self instructions below are sampling estimates; share is of guest instructions. Sampling
does not provide calls or instructions/call: those remain N/A and need instrumentation.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_typedarray_get_f64_fast | 7.32% | 18,127,168,342 | N/A | N/A |
| get_variable | 5.08% | 12,586,671,975 | N/A | N/A |
| fs_get_numeric_index | 4.67% | 11,555,412,857 | N/A | N/A |
| fs_bit_or | 4.52% | 11,184,165,407 | N/A | N/A |
| fs_element_split_index | 3.99% | 9,885,883,872 | N/A | N/A |
| cast_ref_to_i32_bool | 3.48% | 8,605,862,638 | N/A | N/A |
| get_property_or_array_value | 3.07% | 7,611,700,097 | N/A | N/A |
| fs_box_number | 2.90% | 7,169,876,459 | N/A | N/A |
| fs_typedarray_set_f64_fast | 2.63% | 6,508,787,149 | N/A | N/A |
| fs_read_named_property_at | 2.58% | 6,380,335,084 | N/A | N/A |
| fs_call_scalar_split | 2.16% | 5,354,744,372 | N/A | N/A |
| fs_set_numeric_index | 2.02% | 5,005,036,486 | N/A | N/A |
| fs_set_numeric_number | 1.38% | 3,411,560,264 | N/A | N/A |
| add | 1.11% | 2,747,940,026 | N/A | N/A |
| is_null_or_undefined | 0.86% | 2,124,771,795 | N/A | N/A |
| set_property_value_at | 0.80% | 1,979,706,336 | N/A | N/A |
| fs_lazy_value | 0.80% | 1,976,823,270 | N/A | N/A |
| fs_pair_add_ns_split | 0.75% | 1,853,532,458 | N/A | N/A |
| fs_pair_add_rn_split | 0.64% | 1,580,247,107 | N/A | N/A |
| fs_read_method_at | 0.61% | 1,513,682,840 | N/A | N/A |
| fs_string_write | 0.55% | 1,362,993,216 | N/A | N/A |
| fs_bit_ushr | 0.54% | 1,329,776,468 | N/A | N/A |
| fs_pair_add_ln_split | 0.51% | 1,262,746,710 | N/A | N/A |
| fs_bit_shl | 0.50% | 1,244,006,521 | N/A | N/A |
| fs_property_split_at | 0.49% | 1,222,438,550 | N/A | N/A |
| fs_pair_local_box | 0.47% | 1,152,848,643 | N/A | N/A |
| loose_equal | 0.45% | 1,104,130,127 | N/A | N/A |
| fs_call_scalar0 | 0.44% | 1,091,592,365 | N/A | N/A |
| set_property_value_miss | 0.42% | 1,048,628,966 | N/A | N/A |
| set_property_or_array_value | 0.34% | 838,717,609 | N/A | N/A |
| fs_read_named_property_miss | 0.32% | 796,321,172 | N/A | N/A |
| fs_call_scalar1 | 0.32% | 788,709,751 | N/A | N/A |
| fs_call_scalar3 | 0.32% | 788,620,829 | N/A | N/A |
| sub | 0.26% | 640,782,096 | N/A | N/A |
| fs_bitwise | 0.26% | 637,161,481 | N/A | N/A |
| fs_lazy_box | 0.25% | 608,291,850 | N/A | N/A |
| fs_bit_and | 0.24% | 598,002,071 | N/A | N/A |
| fs_call_scalar | 0.23% | 577,080,698 | N/A | N/A |
| fs_set_number_key | 0.22% | 538,065,704 | N/A | N/A |
| fs_pair_add_rr_split | 0.21% | 519,562,075 | N/A | N/A |
| fs_is_uint8array | 0.20% | 501,369,503 | N/A | N/A |
| IsLessThan | 0.20% | 498,743,065 | N/A | N/A |
| fs_bit_shr | 0.20% | 487,211,361 | N/A | N/A |
| ToNumeric | 0.19% | 465,316,567 | N/A | N/A |
| fs_new_instance | 0.17% | 411,940,592 | N/A | N/A |
| is_false | 0.16% | 399,801,139 | N/A | N/A |
| ToPrimitive | 0.16% | 398,416,892 | N/A | N/A |
| ToNumber | 0.16% | 385,683,816 | N/A | N/A |
| fs_element_split_key | 0.15% | 381,860,699 | N/A | N/A |
| fs_compact_append | 0.15% | 380,159,399 | N/A | N/A |

## Fixed-work matrix

Whole-process instructions, runtime/units primed; Before -> Final isolates this batch.
Main 53bb includes newer lane changes. PLB inputs: 10/10000/100. Page: five-run warm medians (bimodal 339/344M).

| Workload | Before G | Final G | Change | Main 53bb G |
| --- | ---: | ---: | ---: | ---: |
| box2d | 1.9583 | 1.9405 | -0.91% | 1.9580 |
| code-load | 5.2278 | 5.2279 | +0.00% | 5.3266 |
| crypto | 1.1651 | 1.1469 | -1.56% | 1.1630 |
| deltablue | 1.4804 | 1.4763 | -0.28% | 1.4799 |
| earley-boyer | 1.1609 | 1.1500 | -0.94% | 1.1603 |
| gbemu | 9.7901 | 9.6794 | -1.13% | 9.7697 |
| mandreel | 63.3703 | 61.4328 | -3.06% | 62.9994 |
| navier-stokes | 2.1538 | 2.1367 | -0.79% | 2.1536 |
| pdfjs | 3.7982 | 3.7584 | -1.05% | 3.7883 |
| raytrace | 1.5352 | 1.5277 | -0.48% | 1.5349 |
| regexp | 4.4545 | 4.4456 | -0.20% | 4.4522 |
| richards | 1.2211 | 1.2165 | -0.38% | 1.2198 |
| splay | 4.3859 | 4.3793 | -0.15% | 4.0223 |
| typescript | 17.6761 | 17.6155 | -0.34% | 17.6653 |
| zlib | 158.6806 | 156.6834 | -1.26% | 150.0109 |
| plb-binarytrees | 0.2273 | 0.2256 | -0.73% | 0.1745 |
| plb-nbody | 0.4514 | 0.4450 | -1.42% | 0.4255 |
| plb-spectral-norm | 0.3900 | 0.3851 | -1.24% | 0.3898 |
| page | 0.3395 | 0.3391 | -0.14% | 0.3437 |
| startup | 0.0263 | 0.0263 | -0.03% | 0.0261 |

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
