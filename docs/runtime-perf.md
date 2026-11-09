# Numeric runtime performance

Isolated batch: **251.700268 -> 249.072093G instructions (-1.0442%)**.
Release vs supplied main: **265.808368 -> 245.571969G (-7.613%)**; includes the trunk integration and other lanes.
Isolated native runtime text **8,581,120 -> 8,564,736 B (-16 KiB)**; portable runtime Wasm +51 B. No RSS win established.

| Commit | Change | Isolated effect |
| --- | --- | --- |
| b5210120, 414b4052 | resolve requested trunk merge; add fixed-work/regression coverage | source and diagnostics only |
| cfe393f2 | wide ToInt32 significand extraction | matrix -0.0320%; large conversions save 7–8 instructions/iteration; helper 320 -> 224 native B |
| 83baa71b | IEEE magnitude guard in unit-local ToInt32 | matrix -0.8365%; unboxed driver saves ~3 instructions/iteration |
| 681daeb2 | primitive Number bypass in ToNumeric | matrix -0.2042%; mixed drivers save 98–109 instructions/iteration |
| a10a2cc3 | primitive BigInt bypass too | matrix +0.0268% vs Number-only; BigInt driver saves another 254 instructions/iteration |

Mixed Number drivers retain an 82–103 instruction saving vs baseline after the BigInt follow-up; BigInt pairs save 224 vs baseline.
For exponents 63..83, significand shifts replace floating modulo. Positive zero in the cold path preserves ToInt32 semantics and prevents common-path register moves.
Addition cast-guard trial discarded: emitted native code was identical. The first significand form added hot moves and was discarded.

## Method and correctness

20 fixed workloads: 15 Zoo scripts (17 scores), three PLB kernels, page and startup. Ready runtimes and primed units; CPUs 20–29, no timing lock.
Runtime-loop/release runtime Wasm/native text, all 20 unit Wasm files and 36 unit native text sections match byte for byte. Host-profile process counts are never mixed.
472 library tests pass (22 ignored); 16 final whole-module variants pass; encode-checked threshold-2 corpus: 10 variants, 62 entries, 30 compilations.
Threshold-inf corpus: 10 variants, 39,684 interpreter entries, zero compilations, zero failures. No Test262 runner invoked. agents.py check passes.
Signed zero, NaN, exponent boundaries/mixed mantissas, immutable aliases, wrappers, BigInts, prototype hooks, conversion/error order and general fallbacks are covered.
No new allocations, copies, retained roots/capacities, host crossings, cache ABI or unit format. Number and BigInt boxes are reused exactly as the old conversion returned them.
Counter probe is separate; its runtime SHA matches the measured CLI. Diagnostic SharedArrayBuffer support is absent for spectral-norm; normal CLI spectral-norm passes.
An initial misplaced lib filter selected ignored Rust probes; corrected focused runs pass. No Test262 runner was invoked.

## Top 50 helpers, final release

Self instructions are sampling estimates including inlining effects. Entries cover 19/20 workloads and are logical-entry lower bounds.
Dynamic-unit-local helpers are uninstrumented. Zero counts mean unavailable; instructions/entry are upper estimates.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 8.97% | 19,562,010,534 | >=0 | N/A |
| fs_get_numeric_index | 8.16% | 17,788,455,342 | >=114,759,054 | <=155.0 |
| get_variable | 5.49% | 11,963,676,930 | >=144,864,509 | <=82.6 |
| fs_bit_or | 3.46% | 7,540,327,584 | >=75,327,183 | <=100.1 |
| get_property_or_array_value | 3.24% | 7,073,284,622 | >=44,473,729 | <=159.0 |
| fs_read_named_property_at | 2.79% | 6,081,334,094 | >=97,411,820 | <=62.4 |
| fs_box_number | 2.71% | 5,900,816,035 | >=302,621,897 | <=19.5 |
| fs_typedarray_set_f64_fast | 2.61% | 5,690,060,793 | >=80,619,234 | <=70.6 |
| fs_set_numeric_number | 2.33% | 5,071,893,492 | >=71,374,126 | <=71.1 |
| fs_set_numeric_index | 2.32% | 5,068,045,743 | >=53,018,869 | <=95.6 |
| add | 2.08% | 4,542,125,379 | >=65,260,888 | <=69.6 |
| fs_element_split_index | 1.92% | 4,181,385,471 | >=37,331,861 | <=112.0 |
| fs_typedarray_get_f64_fast | 1.71% | 3,719,303,273 | >=45,024,048 | <=82.6 |
| fs_pair_add_rn_split | 1.22% | 2,648,854,287 | >=44,238,883 | <=59.9 |
| set_property_value_at | 1.17% | 2,554,369,593 | >=24,326,110 | <=105.0 |
| cast_ref_to_i32_bool | 1.13% | 2,473,235,646 | >=86,450,109 | <=28.6 |
| fs_lazy_value | 0.80% | 1,737,556,777 | >=18,910,307 | <=91.9 |
| fs_call_scalar1_split | 0.64% | 1,405,380,428 | >=12,727,248 | <=110.4 |
| fs_read_method_at | 0.63% | 1,375,124,403 | >=16,802,261 | <=81.8 |
| set_property_or_array_value | 0.55% | 1,208,781,899 | >=11,528,956 | <=104.8 |
| fs_bit_ushr | 0.55% | 1,190,985,120 | >=13,325,058 | <=89.4 |
| fs_string_write | 0.54% | 1,183,331,839 | >=2,895,472 | <=408.7 |
| fs_property_split_at | 0.52% | 1,134,417,881 | >=18,123,537 | <=62.6 |
| loose_equal | 0.48% | 1,047,105,572 | >=16,154,312 | <=64.8 |
| fs_bit_shl | 0.47% | 1,015,631,937 | >=14,426,851 | <=70.4 |
| set_property_value_miss | 0.39% | 849,049,394 | >=6,755,034 | <=125.7 |
| fs_is_uint8array | 0.39% | 845,322,977 | >=51,112,863 | <=16.5 |
| fs_call_scalar0 | 0.34% | 751,575,828 | >=7,128,444 | <=105.4 |
| fs_lazy_box | 0.33% | 717,256,551 | >=17,760,144 | <=40.4 |
| fs_pair_local_box | 0.33% | 710,408,045 | >=12,513,483 | <=56.8 |
| fs_pair_add_ns_split | 0.32% | 704,873,614 | >=13,779,647 | <=51.2 |
| fs_call_scalar1 | 0.32% | 697,326,006 | >=5,950,602 | <=117.2 |
| fs_pair_add_rr_split | 0.31% | 665,300,337 | >=14,548,790 | <=45.7 |
| fs_bit_and | 0.30% | 657,918,795 | >=8,577,745 | <=76.7 |
| fs_bitwise | 0.27% | 592,954,666 | >=3,786,053 | <=156.6 |
| fs_pair_add_lr_split | 0.27% | 591,246,486 | >=10,044,758 | <=58.9 |
| fs_call_scalar3 | 0.27% | 582,284,507 | >=1,365,859 | <=426.3 |
| fs_pair_add_ln_split | 0.26% | 574,565,173 | >=14,994,211 | <=38.3 |
| is_null_or_undefined | 0.26% | 558,820,773 | >=58,714,990 | <=9.5 |
| ToNumber | 0.25% | 534,120,755 | >=7,725,038 | <=69.1 |
| ToNumeric | 0.23% | 509,349,856 | >=12,209,099 | <=41.7 |
| fs_read_named_property_miss | 0.23% | 506,301,160 | >=7,087,262 | <=71.4 |
| fs_pair_add_nr_split | 0.22% | 488,010,226 | >=12,738,732 | <=38.3 |
| fs_call_scalar | 0.21% | 467,046,126 | >=32,320,896 | <=14.5 |
| fs_get_property_value_walk | 0.20% | 444,304,388 | >=1,167,538 | <=380.5 |
| fs_call_scalar2 | 0.20% | 427,013,083 | >=3,267,792 | <=130.7 |
| ToPrimitive | 0.19% | 408,916,832 | >=7,412,930 | <=55.2 |
| strict_equal | 0.18% | 389,127,929 | >=4,980,556 | <=78.1 |
| fs_new_literal | 0.17% | 380,102,732 | >=970,967 | <=391.5 |
| sub | 0.17% | 361,201,288 | >=5,080,452 | <=71.1 |

## Release fixed-work matrix

| Workload | Main G | Final G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.9402 | 1.8841 | -2.891% |
| code-load | 5.3267 | 5.3195 | -0.135% |
| crypto | 1.1448 | 0.9188 | -19.741% |
| deltablue | 1.4758 | 1.4525 | -1.578% |
| earley-boyer | 1.1494 | 1.1412 | -0.708% |
| gbemu | 9.6591 | 9.0745 | -6.053% |
| mandreel | 61.0618 | 57.3881 | -6.016% |
| navier-stokes | 2.1365 | 1.9800 | -7.325% |
| pdfjs | 3.7484 | 3.5792 | -4.513% |
| raytrace | 1.5275 | 1.4893 | -2.502% |
| regexp | 4.4433 | 4.3923 | -1.147% |
| richards | 1.2152 | 1.1981 | -1.402% |
| splay | 4.0157 | 3.9462 | -1.729% |
| typescript | 17.6046 | 17.4197 | -1.050% |
| zlib | 148.0178 | 133.0778 | -10.093% |
| plb-binarytrees | 0.1728 | 0.1567 | -9.321% |
| plb-nbody | 0.4191 | 0.4126 | -1.547% |
| plb-spectral-norm | 0.3849 | 0.3729 | -3.120% |
| page | 0.3386 | 0.3421 | +1.032% |
| startup | 0.0261 | 0.0261 | +0.256% |

## Page, preparation and remaining memory costs

Cold page, ready runtime/engines, seven runs: 1.152454 -> 1.153826G instructions; faults 11,396 -> 11,157.
Least page RSS 63.59 -> 66.65 MiB; sampled private peaks (2ms) 38.77 -> 40.04 MiB.
Warm startup, nine direct-RSS runs: supplied main/final 15.50/23.14 MiB, faults 1,200/1,137. Isolated runtime-loop RSS 15.42 -> 15.18 MiB.
The release startup RSS increase vs supplied main remains unattributed; it is absent in the isolated host profile. Attribute fixed host/image residency with smaps and fault call paths before claiming a memory improvement.
Warm startup process instructions: 26.360/26.397M main/final (+0.141%; includes integration). Isolated matrix startup stays within 0.04%.
Bowser base preparation, ready runtime: 0.933239 -> 0.933227G; least RSS 57.5/60.6 MiB. Three runs.
Bowser typescript preparation, ready runtime: 1.351239 -> 1.350957G; least RSS 79.4/81.4 MiB. Three runs.
QuickJS head-to-head, seven runs on locked CPU 15: page F/Q 178/194 ms, RSS 67.6/35.0 MiB, faults 11,188/8,679. Shared-host timings describe this run only.
Six setup-subtracted Zoo instruction kernels improve 1.16%–19.78% vs supplied main. RSS/fault gaps to QuickJS remain.
CLI SHAs main/final: 7093ff1356d68339/24aca5dbcc21f024. Raw receipts/profiles/proofs: target/runtime-loop-work/numbers5-* and micro-{int32-sunk,inline,tonumeric,bigint}.

## Zoo scores

Three-run medians, original harness, locked CPU 14 on the shared host. Dispersion prevents claims of isolated wall-score wins.

| Score | Ferroscript | QuickJS-NG | F/Q |
| --- | ---: | ---: | ---: |
| Richards | 2,023 | 1,168 | 1.73 |
| DeltaBlue | 1,964 | 1,136 | 1.73 |
| Crypto | 3,112 | 1,167 | 2.67 |
| RayTrace | 3,996 | 2,422 | 1.65 |
| EarleyBoyer | 6,361 | 2,336 | 2.72 |
| RegExp | 821 | 391 | 2.10 |
| Splay | 5,346 | 2,594 | 2.06 |
| SplayLatency | 4,360 | 5,549 | 0.79 |
| NavierStokes | 5,243 | 1,798 | 2.92 |
| PdfJS | 7,052 | 4,953 | 1.42 |
| Mandreel | 1,067 | 937 | 1.14 |
| MandreelLatency | 7,863 | 5,633 | 1.40 |
| Gameboy | 8,200 | 8,022 | 1.02 |
| CodeLoad | 381 | 20,390 | 0.02 |
| Box2D | 6,121 | 5,300 | 1.15 |
| zlib | 2,176 | 2,227 | 0.98 |
| Typescript | 26,432 | 14,407 | 1.83 |

Direct truthiness-cast trial: helper 688 -> 624 native B and full native text -8 KiB, but fixed-driver instructions flat; discarded before the full matrix.
Splay still spends ~1.7G sampled instructions in two mark-compact routines. Property/call and indexed/typed-array hotspots remain with their owners.
Next: add/pair arithmetic, generated-helper counts across dynamic units and diagnostic shared-memory services; fixed-memory/GC work remains with its owners.
Integration: merged test262/trunk for the current numbers session; retained this lane report.

## Runtime arrays: numeric misses and loaded cells

8095d7e8 / ea794925 / 040e0b23: boxed Array misses reuse the prototype guard; proven-index split/int32 reads return missing results inline and reuse loaded cells.
Combined micros: hole-to-int32 -23.7–23.9%, out-of-range int32 -30.9%, object-cell arithmetic -1.2%; populated controls within 0.10%.
Key readers stay compact after native inspection found a saved-register cost (Crypto +0.50%); the final control returns to baseline.
Release/main fixed matrix 246.024883→232.313116G (-5.573%), including inherited changes; no broad lane-only gain claimed.
Core Wasm +110 B, native text/cwasm size unchanged; nine native packages and four shared units match loop/release. No new guest state; no RSS win established.
473 library tests plus both focused module configurations and both linked corpora pass. No Test262 runner/suite invoked.
[Runtime arrays report](runtime-arrays.md) contains the full matrix, top 50 with entry bounds, page/preparation/memory receipts and Zoo scores.
