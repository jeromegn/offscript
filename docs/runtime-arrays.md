# Runtime arrays lane

Baseline c3e49f59; final CLI 4e56a29963ca, probe bbc68a554528; frozen main CLI 7093ff1356d68339. Ready runtimes/units, fixed work, CPUs 20–29, perf stat instructions:u. Earlier Array optimizations remain.

## Changes

| Commit / change | Before G | After G | Lane-only change | Native helper bytes |
| --- | ---: | ---: | ---: | --- |
| 5c1eade6 boxed numeric stores | 257.869915 | 257.489862 | -0.147% | 2,080→1,796 |
| c15b285d large boxed typed reads | 257.489862 | 256.276906 | -0.471% | 2,520→3,168 |
| 87c41f11 frozen-cell early rejection | 256.276906 | 256.280482 | +0.001% | 1,796→1,936 |
| 50703a0f element-width shifts | 256.280482 | 256.275374 | -0.002% | 665→600; no idiv |

Total lane-only **-0.618%**; release vs main **-4.272%** (includes earlier/integrator changes).
Three-rep micros: boxed stores -2.762%; large Float32 reads -1.498%; small reads +0.447%; tracking lengths -0.555%. Frozen 262,144-cell Array: 409.733→362.495M instructions (-11.53%), faults 3,566→2,794 (-21.65%); repeat confirms.
Avoids O(n) backing/Number materialization. RSS gap 4.35 MiB initially, 1.78 MiB on repeat: no stable >3 MiB claim.
Discarded brand-cast rewrite: byte-identical 164-byte native code. General semantic fallbacks remain.

## Fixed-work matrix

| Workload | Main release G | Final release G | Lane-only loop change |
| --- | ---: | ---: | ---: |
| box2d | 1.9402 | 1.9370 | -0.003% |
| code-load | 5.3283 | 5.3304 | -0.014% |
| crypto | 1.1446 | 1.1144 | -0.009% |
| deltablue | 1.4758 | 1.4756 | -0.011% |
| earley-boyer | 1.1494 | 1.1487 | +0.010% |
| gbemu | 9.6591 | 9.5244 | -0.010% |
| mandreel | 61.0618 | 59.1857 | -1.095% |
| navier-stokes | 2.1365 | 2.0067 | -0.132% |
| pdfjs | 3.7484 | 3.7301 | -0.030% |
| raytrace | 1.5275 | 1.5270 | +0.006% |
| regexp | 4.4433 | 4.4385 | +0.016% |
| richards | 1.2152 | 1.2147 | -0.037% |
| splay | 4.0157 | 4.0156 | -0.000% |
| typescript | 17.6046 | 17.5965 | -0.020% |
| zlib | 148.0177 | 138.8782 | -0.661% |
| plb-binarytrees | 0.1728 | 0.1728 | +0.002% |
| plb-nbody | 0.4191 | 0.4180 | +0.070% |
| plb-spectral-norm | 0.3849 | 0.3785 | -0.008% |
| page | 0.3434 | 0.3407 | -0.039% |
| startup | 0.0261 | 0.0261 | -0.089% |

## Top 50 runtime helpers

Sampled self estimates, guest shares; calls and instructions/call N/A. Final artifacts: target/runtime-loop-work/arrays-session3-final-release/.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_element_int32_index | 8.27% | 18,747,791,011 |
| fs_get_numeric_index | 8.16% | 18,506,364,893 |
| fs_bit_or | 4.50% | 10,199,794,853 |
| get_variable | 4.20% | 9,517,469,215 |
| get_property_or_array_value | 3.86% | 8,749,833,270 |
| fs_box_number | 3.51% | 7,968,218,455 |
| fs_read_named_property_at | 3.04% | 6,902,524,052 |
| fs_typedarray_set_f64_fast | 2.97% | 6,745,500,812 |
| fs_set_numeric_number | 2.75% | 6,243,327,971 |
| fs_element_split_index | 1.97% | 4,473,151,318 |
| fs_set_numeric_index | 1.96% | 4,440,046,340 |
| fs_call_scalar_split | 1.91% | 4,321,961,006 |
| add | 1.20% | 2,710,480,844 |
| fs_typedarray_get_f64_fast | 1.18% | 2,680,453,847 |
| cast_ref_to_i32_bool | 1.10% | 2,495,119,121 |
| fs_lazy_value | 1.06% | 2,411,304,899 |
| fs_pair_add_rn_split | 1.06% | 2,406,879,199 |
| set_property_value_at | 0.91% | 2,067,931,907 |
| fs_pair_add_rr_split | 0.85% | 1,933,185,615 |
| fs_bit_ushr | 0.79% | 1,787,448,340 |
| fs_bit_shl | 0.65% | 1,479,823,668 |
| fs_pair_add_ns_split | 0.62% | 1,406,990,755 |
| fs_read_method_at | 0.61% | 1,389,589,985 |
| fs_pair_add_lr_split | 0.56% | 1,273,754,081 |
| set_property_or_array_value | 0.54% | 1,229,891,955 |
| fs_string_write | 0.54% | 1,214,934,131 |
| fs_property_split_at | 0.53% | 1,206,348,103 |
| loose_equal | 0.51% | 1,152,739,263 |
| IsLessThan | 0.49% | 1,100,456,229 |
| set_property_value_miss | 0.43% | 969,382,879 |
| fs_pair_local_box | 0.37% | 840,917,843 |
| fs_read_named_property_miss | 0.37% | 840,363,518 |
| is_null_or_undefined | 0.37% | 839,790,753 |
| fs_is_uint8array | 0.36% | 819,787,215 |
| fs_call_scalar0 | 0.36% | 809,769,674 |
| fs_call_scalar1 | 0.35% | 802,184,696 |
| fs_lazy_box | 0.35% | 790,329,995 |
| fs_pair_add_ln_split | 0.34% | 772,645,783 |
| fs_bit_and | 0.28% | 638,573,504 |
| ToNumber | 0.27% | 605,412,031 |
| fs_pair_add_nr_split | 0.24% | 542,878,291 |
| fs_bitwise | 0.24% | 539,894,972 |
| ToPrimitive | 0.24% | 537,430,290 |
| ToNumeric | 0.23% | 512,431,958 |
| fs_bit_shr | 0.21% | 475,199,324 |
| strict_equal | 0.20% | 461,242,492 |
| is_primitive | 0.20% | 453,191,616 |
| fs_call_scalar3 | 0.18% | 413,203,875 |
| sub | 0.18% | 405,665,597 |
| fs_call_scalar | 0.16% | 357,993,794 |

## Checks and memory

Library: 467 passed, 22 ignored; default/unoptimized focused JS cases pass. No Test262 suite execution.
Encode-checked threshold-2 and independent-inf corpora: 10 general + six width case executions each, zero failures.
One mistargeted ignored-probe run: eight missing inputs, one unavailable lazy context; corrected selections pass.
Final 9 distributed + 44 private-cache native objects match loop code. Distributed .text 10,948,608; cwasm 15,512,520 bytes unchanged. Core .text 8,605,696; cwasm 12,281,752 unchanged; Wasm +312 bytes. No new guest allocations/copies/caches/roots/layouts on ordinary paths.
Cold-unit page, five reps: 343.420→340.608M instructions; faults 11,304→11,304; peak 63.88→64.51 MiB.
Page median private dirty 40.47→40.63 MiB; total private varies with shared mappings. No general RSS improvement.
Cold-unit startup: 26.101→26.096M; faults 2,841→2,836; warm-unit floor remains about 14.7–14.8 MiB.
Bowser prepare (three reps): base 0.933220→0.933064G; TypeScript 1.351201→1.349175G; faults essentially flat.

## Zoo scores

CPU 15, both quiet locks, shared host, three-run medians; full suite before final length-only change.

| Score | QuickJS | Default | D/Q | Tiered | T/Q |
| --- | ---: | ---: | ---: | ---: | ---: |
| Richards | 1131 | 1755 | 1.552 | 1679 | 1.485 |
| DeltaBlue | 1088 | 1752 | 1.610 | 1716 | 1.577 |
| Crypto | 1122 | 2333 | 2.079 | 2316 | 2.064 |
| RayTrace | 1936 | 3430 | 1.772 | 3278 | 1.693 |
| EarleyBoyer | 2126 | 5851 | 2.752 | 4734 | 2.227 |
| RegExp | 391 | 780 | 1.995 | 704 | 1.801 |
| Splay | 2836 | 5435 | 1.916 | 4402 | 1.552 |
| SplayLatency | 6531 | 4198 | 0.643 | 3845 | 0.589 |
| NavierStokes | 1759 | 4908 | 2.790 | 3139 | 1.785 |
| PdfJS | 4877 | 6300 | 1.292 | 3909 | 0.802 |
| Mandreel | 926 | 1017 | 1.098 | 826 | 0.892 |
| MandreelLatency | 5608 | 8028 | 1.432 | 2791 | 0.498 |
| Gameboy | 7781 | 7482 | 0.962 | 4444 | 0.571 |
| CodeLoad | 18111 | 323 | 0.018 | 3379 | 0.187 |
| Box2D | 4540 | 5120 | 1.128 | 2523 | 0.556 |
| zlib | 2175 | 2036 | 0.936 | 2194 | 1.009 |
| Typescript | 10623 | 20233 | 1.905 | 12182 | 1.147 |
| **Geomean (17)** | | | **1.158** | | **1.016** |

Final Gameboy wall refresh cancelled after quiet-slot contention; final instruction matrix and length micro above are complete.

## Head-to-head

CPU 14 quiet locks, shared host, three medians, ready runtimes; pre-length build; optional final refresh cancelled after quiet-slot contention.

| Workload | Wall s F/Q | Peak MiB F/Q | Faults F/Q |
| --- | ---: | ---: | ---: |
| print(0) prepare | 0.015/0.005 | 29.6/3.5 | 1,630/258 |
| base prepare | 0.172/0.211 | 59.3/34.9 | 10,012/8,630 |
| TypeScript prepare | 0.245/0.272 | 80.4/66.2 | 17,076/16,666 |
| page | 0.188/0.199 | 64.4/35.1 | 11,382/8,678 |

Next: fused int32/storage dispatch; boxing belongs to runtime-perf. User forbids self-merge despite lane note; integrator must reconcile trunk.
