# Runtime arrays lane

Baseline 381d8098; release CLI 5fce7cd55135952f; frozen main CLI 7093ff1356d68339.
Artifacts: target/runtime-loop-work/arrays-s5-*. Runtime/units primed untimed; fixed work on CPUs 20–29,
perf stat instructions:u. Wall scores use CPU 15 with both timing locks.

## Accepted changes

| Commit | Change | Before G | After G | Isolated effect |
| --- | --- | ---: | ---: | ---: |
| ab86f152 | fuse boxed linear stores | 249.047719 | 248.360480 | -0.276% |
| 563bc3c5 | Wasm ToUint8Clamp | 248.360480 | 248.148670 | -0.085% |
| ed02be25 | fuse linear Int16/Uint16 access | 248.148670 | 245.204520 | -1.186% |
| 276f2b7d | Object-first boxed stores | 245.204520 | 245.037264 | -0.068% |
| b7e3b9d7 | Object-first boxed reads | 245.037264 | 242.929144 | -0.860% |

Lane-only **-2.457%**. Release vs frozen main **-9.294%**, including inherited changes.
All 20 outputs match baseline; loop/release native code matches 9 distributed and 44 release-cache objects.
Three-rep micros: fused stores -1.55% large / +0.22% small; clamps -1.00% / -2.40%; i16 -2.60% / +0.04%.
Dispatch tradeoffs: typed stores -0.22% large / -0.45% small, Array stores +1.06%;
typed reads -1.25%, Array reads +1.06%, arguments -0.27%. Navier-stokes rises ~0.34% over both reorderings.
No new guest allocations/copies/roots/caches/layouts/retention; temporary WAT Strings exist during runtime generation.
Core Wasm +644 bytes; all 9 native images retain 10,928,128 text / 15,498,384 cwasm bytes. No memory win claimed.

## Fixed-work matrix

| Workload | Before loop G | Final loop G | Change | Final release G |
| --- | ---: | ---: | ---: | ---: |
| box2d | 1.923120 | 1.927646 | +0.235% | 1.917935 |
| code-load | 5.741225 | 5.741332 | +0.002% | 5.319468 |
| crypto | 1.102983 | 1.098733 | -0.385% | 1.095581 |
| deltablue | 1.455465 | 1.455609 | +0.010% | 1.453379 |
| earley-boyer | 1.150698 | 1.152126 | +0.124% | 1.143807 |
| gbemu | 9.412191 | 9.320564 | -0.973% | 9.292745 |
| mandreel | 57.059704 | 53.170204 | -6.817% | 52.984277 |
| navier-stokes | 1.980397 | 1.986777 | +0.322% | 1.984864 |
| pdfjs | 3.840509 | 3.832223 | -0.216% | 3.635101 |
| raytrace | 1.500570 | 1.501369 | +0.053% | 1.498974 |
| regexp | 4.414856 | 4.425457 | +0.240% | 4.419537 |
| richards | 1.202740 | 1.203277 | +0.045% | 1.201414 |
| splay | 4.009590 | 4.009588 | -0.000% | 4.007860 |
| typescript | 17.567226 | 17.575032 | +0.044% | 17.487234 |
| zlib | 135.256955 | 133.097102 | -1.597% | 132.339284 |
| plb-binarytrees | 0.172999 | 0.173003 | +0.002% | 0.172137 |
| plb-nbody | 0.411307 | 0.413872 | +0.624% | 0.413021 |
| plb-spectral-norm | 0.375569 | 0.375531 | -0.010% | 0.374411 |
| page | 0.442881 | 0.442953 | +0.016% | 0.342874 |
| startup | 0.026734 | 0.026746 | +0.045% | 0.026077 |

## Top 50 runtime helpers

Self-instruction estimates as guest share; runtime clones included, program bodies/unresolved names excluded.
Calls/instructions per call unavailable without instrumentation.

| Helper | Guest share | Estimated instructions |
| --- | ---: | ---: |
| fs_get_numeric_index | 8.62% | 18,414,402,345 |
| fs_element_int32_index | 8.61% | 18,409,856,373 |
| get_variable | 4.79% | 10,238,684,584 |
| fs_bit_or | 3.75% | 8,013,003,207 |
| fs_box_number | 3.44% | 7,356,410,115 |
| fs_set_numeric_number | 3.02% | 6,459,417,926 |
| fs_set_numeric_index | 3.02% | 6,448,399,317 |
| fs_read_named_property_at | 3.01% | 6,441,684,779 |
| get_property_or_array_value | 2.90% | 6,193,226,567 |
| fs_local_fs_unboxed_fs_bit_or_6 | 2.01% | 4,295,519,459 |
| add | 1.85% | 3,958,684,787 |
| fs_element_split_index | 1.79% | 3,834,452,974 |
| set_property_value_at | 1.20% | 2,569,842,567 |
| cast_ref_to_i32_bool | 1.16% | 2,473,424,743 |
| fs_pair_add_rn_split | 1.07% | 2,289,665,961 |
| fs_local_fs_unboxed_sub_2 | 0.91% | 1,936,795,021 |
| fs_bit_ushr | 0.80% | 1,706,151,090 |
| fs_call_scalar1_split | 0.78% | 1,661,687,730 |
| fs_local_fs_unboxed_fs_bit_shr_6 | 0.76% | 1,620,514,346 |
| fs_bit_shl | 0.75% | 1,600,011,723 |
| fs_local_fs_unboxed_fs_bit_or_2 | 0.70% | 1,488,472,541 |
| fs_read_method_at | 0.69% | 1,466,392,087 |
| fs_lazy_value | 0.65% | 1,399,789,616 |
| fs_local_fs_unboxed_fs_bit_shr_2 | 0.64% | 1,374,503,695 |
| fs_property_split_at | 0.64% | 1,367,074,277 |
| set_property_or_array_value | 0.56% | 1,193,818,540 |
| fs_string_write | 0.56% | 1,187,628,516 |
| fs_pair_add_ns_split | 0.53% | 1,134,749,718 |
| fs_local_fs_unboxed_fs_bit_and_2 | 0.52% | 1,103,975,601 |
| loose_equal | 0.51% | 1,095,992,500 |
| fs_local_fs_unboxed_fs_bit_and_6 | 0.49% | 1,038,736,799 |
| fs_local_fs_unboxed_fs_bit_shl_2 | 0.42% | 906,068,088 |
| fs_local_fs_unboxed_fs_bit_xor_1 | 0.42% | 903,716,968 |
| is_null_or_undefined | 0.41% | 875,524,858 |
| fs_call_scalar0 | 0.40% | 851,716,885 |
| set_property_value_miss | 0.40% | 844,647,714 |
| IsLessThan | 0.39% | 833,587,153 |
| fs_read_named_property_miss | 0.38% | 819,301,494 |
| fs_is_uint8array | 0.38% | 815,448,446 |
| fs_call_scalar1 | 0.37% | 798,455,671 |
| fs_local_fs_unboxed_fs_bit_shl_6 | 0.36% | 779,872,398 |
| fs_bitwise | 0.35% | 744,847,540 |
| fs_lazy_box | 0.33% | 712,599,111 |
| fs_local_fs_unboxed_fs_bit_and_9 | 0.33% | 700,380,270 |
| fs_pair_local_box | 0.29% | 623,590,464 |
| fs_pair_add_ln_split | 0.28% | 608,949,686 |
| fs_bit_and | 0.27% | 580,728,788 |
| fs_typedarray_get_f64_fast | 0.25% | 533,837,588 |
| fs_pair_add_rr_split | 0.25% | 526,489,754 |
| fs_pair_add_nr_split | 0.24% | 520,533,219 |

## Validation and memory

Library: **467 passed, 22 ignored**; focused whole modules: **22 executions**, default/unoptimized.
Encode-checked threshold-2 and independent-inf corpora: **22 cases each**, zero failures/regressions.
6fb676a8 adds large fixed-view resize/regrow assertions: two module executions and two cases per corpus pass.
agents.py check passes. Misplaced wrapper filters ran ignored diagnostics (9 fixture/env failures); corrected.
No Test262 conformance cases ran. QuickJS has a separately reproduced NaN-index property discrepancy.
Cold units, ready runtime, release vs frozen main, three reps: page 1.153881→1.153288G instructions;
faults 11,320→11,416; min peak 63.66→64.23 MiB; median private dirty 40.680→40.652 MiB.
Cold startup: 101.073→101.452M instructions; faults 2,843→2,856; min peak 39.59→40.31 MiB.
Warm print(0), seven reps: min peak main/release 14.63/14.88 MiB, equal medians; faults 1,128/1,132.
Isolated loop before/after: page 1.261112→1.260843G; faults 11,503→11,493; min peak 65.06→66.01 MiB;
startup 106.640→106.640M; faults 3,050→3,063; min peak 41.19→41.71 MiB. No >3 MiB RSS signal.
Bowser prepare, three reps: base 0.933315→0.933428G; TypeScript 1.351108→1.351272G;
faults 9,282→9,179 / 14,969→14,941. Runtime primed once per probe/configuration.

## Timed comparisons

Shared host, locked CPU 15. Ranges span two three-run medians (RSS minima per run).

| Workload | Wall s (F / Q) | Peak MiB (F / Q) | Faults (F / Q) |
| --- | ---: | ---: | ---: |
| prepare print(0) | 0.015–0.018 / 0.003 | 31.1–31.7 / 3.5 | 1,586–1,597 / 256–262 |
| prepare base.js | 0.147–0.184 / 0.177–0.181 | 55.4–60.8 / 34.9 | 9,967–9,973 / 8,631–8,637 |
| prepare typescript.js | 0.234–0.240 / 0.255–0.311 | 79.7–80.0 / 66.2 | 17,199–17,222 / 16,664–16,666 |
| page (prepare + run) | 0.179–0.219 / 0.187–0.320 | 64.0–64.1 / 35.1 | 11,371–11,388 / 8,679–8,685 |

Zoo score ranges, higher is better; gbemu/Mandreel repeated, other kernels one three-run set.
Timing samples vary substantially; no causal wall-time gain claimed. No harness failures.

| Score | F default warm | F tiered warm | QuickJS-NG |
| --- | ---: | ---: | ---: |
| Gameboy | 6,558–6,718 | 2,197–2,932 | 3,626–5,963 |
| Mandreel | 978–1,079 | 831–901 | 707–979 |
| MandreelLatency | 7,012–7,729 | 2,669–2,890 | 4,629–5,872 |
| zlib | 2,182 | 1,825 | 1,963 |
| NavierStokes | 4,927 | 3,761 | 1,703 |

## Remaining work

Array dispatch has the measured tradeoff above. Shared/tracking/detached/Float16 paths stay general.
Next: profile exact-index validation and small GC typed helpers (concentrated in gbemu).
Boxing/property costs belong to other lanes. Prior brand-cast rewrites emitted identical native code.
