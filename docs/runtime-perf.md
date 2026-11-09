# Numeric runtime performance

Isolated batch: **252.528 -> 251.987G instructions (-0.2141%)** on matching runtime-loop hosts.
Final release vs supplied main: **265.808 -> 250.131G (-5.898%)**; this includes the integrator merge and other lanes.
Native runtime text **8,572,928 -> 8,577,024 B (+4 KiB)**; portable Wasm +176 B. No resident-memory win established.

| Commit | Change | Isolated effect |
| --- | --- | --- |
| 0ee975f5, 9f15ecc9 | entry probe, immutable snapshots, comparable receipts, queued build wait | known-count probe verifies 200,000 entries |
| 01ba57b8 | Number comparisons in >, <=, >= | matrix -0.0713%; 34–40 instructions saved/comparison |
| e7cb4dfe | reuse unchanged unsigned zero-shift operands | matrix -0.0520%; zero shift -15 instructions/op; nonzero +6 |
| 7334c10e | nullable-immediate truthiness guard | matrix -0.0370%; heap values -2 instructions/branch; undefined +6 |
| f7a33c51 | direct cast branches in unsigned shifts | matrix -0.0540%; zero shift another -13 instructions/op; nonzero +1 |
| Entry reporting (this commit) | include JS prelude names, explicit coverage and baseline identity | 19/20 count coverage; all entries reported as lower bounds |

## Method and correctness

Merged trunk in 17d1fd60. Matrix: 15 Zoo scripts (17 scores), three PLB, page and startup; ready runtimes and primed units on CPUs 20–29. Exact process counters use medians of 2–3 runs.
Runtime-loop/release runtime Wasm/native text, all 20 matrix unit Wasm files and 38 unit native text sections match byte for byte; extra micro-driver caches were excluded.
Fast helper builds took 87–136 s, a CLI relink 18 s, release CLI 3m59s on the shared host. Process counts across host profiles are never compared.
470 library tests pass (22 ignored); all 20 encode-checked threshold-2 variants pass (189 entries, 59 compilations); 20 independent inf variants pass.
Both compiler variants pass focused relations, unsigned identity and truthiness; four constant-pool tests and six direct CLI cases pass. NaN, signed zero, BigInts, wrappers and coercion order are covered. No Test262.
Each qualifying non-pool unsigned result avoids a 24-byte Number (native allocation code requests 0x18). No new roots, caches, copies or retained capacity; pool bounds remain 256 + 256 per module.
Counter globals are diagnostic only; no allocation or host call per entry. Known-count shift/relational drivers each report exactly 200,000 entries.
Runtime SHA is checked against the measured CLI. Runtime-loop --counts-cli uses a separately prepared instrumented artifact; --allow-partial-counts explicitly permits diagnostic host gaps.

## Top 50 runtime helpers, final release

Self instructions are sampling estimates, including inlined code. Calls are logical-entry lower bounds, and self instructions/entry are upper estimates.
Entry coverage is 19/20 workloads: diagnostic SharedArrayBuffer support is absent for PLB spectral-norm. CLI spectral-norm passes. Dynamic-unit-local helpers are uninstrumented; zero counts mean unavailable, not unused.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 8.73% | 19,452,868,508 | >=0 | N/A |
| fs_get_numeric_index | 6.17% | 13,748,789,897 | >=114,759,053 | <=119.8 |
| get_variable | 5.21% | 11,604,174,985 | >=144,864,509 | <=80.1 |
| fs_typedarray_get_f64_fast | 3.98% | 8,865,945,584 | >=114,103,254 | <=77.7 |
| get_property_or_array_value | 3.46% | 7,718,329,282 | >=44,473,728 | <=173.5 |
| fs_set_numeric_number | 3.20% | 7,139,030,753 | >=71,374,110 | <=100.0 |
| fs_read_named_property_at | 2.99% | 6,656,898,008 | >=97,411,813 | <=68.3 |
| fs_typedarray_set_f64_fast | 2.85% | 6,346,294,030 | >=80,619,234 | <=78.7 |
| fs_box_number | 2.79% | 6,220,975,538 | >=302,621,829 | <=20.6 |
| fs_set_numeric_index | 2.78% | 6,198,027,949 | >=53,018,869 | <=116.9 |
| fs_bit_or | 2.76% | 6,150,325,131 | >=75,327,183 | <=81.6 |
| add | 2.64% | 5,874,856,050 | >=65,260,888 | <=90.0 |
| fs_element_split_index | 2.51% | 5,581,024,954 | >=37,331,858 | <=149.5 |
| set_property_value_at | 1.07% | 2,376,853,933 | >=24,326,107 | <=97.7 |
| fs_pair_add_rn_split | 1.05% | 2,329,670,025 | >=44,238,883 | <=52.7 |
| cast_ref_to_i32_bool | 0.98% | 2,173,863,879 | >=86,450,098 | <=25.1 |
| fs_call_scalar1_split | 0.76% | 1,691,178,848 | >=12,727,248 | <=132.9 |
| fs_lazy_value | 0.73% | 1,635,717,448 | >=18,910,305 | <=86.5 |
| fs_read_method_at | 0.61% | 1,353,395,471 | >=16,802,259 | <=80.5 |
| set_property_or_array_value | 0.54% | 1,206,193,308 | >=11,528,960 | <=104.6 |
| fs_string_write | 0.53% | 1,170,710,282 | >=2,982,419 | <=392.5 |
| fs_property_split_at | 0.47% | 1,036,277,809 | >=18,123,539 | <=57.2 |
| loose_equal | 0.43% | 955,516,826 | >=16,154,312 | <=59.1 |
| fs_pair_add_ln_split | 0.42% | 944,837,163 | >=14,994,211 | <=63.0 |
| fs_pair_add_rr_split | 0.40% | 899,216,190 | >=14,548,790 | <=61.8 |
| fs_bit_ushr | 0.40% | 890,774,351 | >=13,325,058 | <=66.8 |
| fs_pair_add_ns_split | 0.39% | 865,316,315 | >=13,779,647 | <=62.8 |
| fs_read_named_property_miss | 0.38% | 839,918,773 | >=7,087,262 | <=118.5 |
| fs_call_scalar0 | 0.38% | 837,891,824 | >=7,128,444 | <=117.5 |
| fs_bit_shl | 0.37% | 826,543,052 | >=14,426,851 | <=57.3 |
| fs_pair_local_box | 0.36% | 798,345,596 | >=12,513,488 | <=63.8 |
| set_property_value_miss | 0.34% | 761,777,210 | >=6,755,034 | <=112.8 |
| fs_call_scalar1 | 0.33% | 739,881,747 | >=5,950,602 | <=124.3 |
| ToPrimitive | 0.32% | 721,772,006 | >=12,300,695 | <=58.7 |
| fs_pair_add_nr_split | 0.32% | 709,891,967 | >=12,738,732 | <=55.7 |
| is_null_or_undefined | 0.31% | 695,094,017 | >=58,714,993 | <=11.8 |
| fs_is_uint8array | 0.28% | 631,603,868 | >=51,112,863 | <=12.4 |
| fs_pair_add_lr_split | 0.28% | 624,414,454 | >=10,044,758 | <=62.2 |
| fs_lazy_box | 0.27% | 610,674,809 | >=17,760,142 | <=34.4 |
| fs_bit_and | 0.27% | 591,108,107 | >=8,577,745 | <=68.9 |
| fs_bitwise | 0.26% | 577,390,153 | >=3,786,053 | <=152.5 |
| ToNumeric | 0.23% | 502,411,358 | >=12,209,060 | <=41.2 |
| less_than | 0.21% | 476,119,359 | >=6,883,679 | <=69.2 |
| ToNumber | 0.20% | 456,309,485 | >=12,612,803 | <=36.2 |
| fs_get_property_value_walk | 0.20% | 446,515,323 | >=1,167,538 | <=382.4 |
| fs_call_scalar3 | 0.19% | 422,736,726 | >=1,365,859 | <=309.5 |
| sub | 0.19% | 420,642,668 | >=5,080,452 | <=82.8 |
| fs_set_number_key | 0.18% | 406,843,192 | >=4,521,767 | <=90.0 |
| fs_local_string_method_at | 0.18% | 402,016,379 | >=3,844,858 | <=104.6 |
| fs_pair_mul_rr_split | 0.18% | 395,550,882 | >=4,150,911 | <=95.3 |

## Release fixed-work matrix

| Workload | Main G | Final G | Change |
| --- | ---: | ---: | ---: |
| box2d | 1.9402 | 1.9104 | -1.540% |
| code-load | 5.3267 | 5.3084 | -0.344% |
| crypto | 1.1448 | 1.0992 | -3.981% |
| deltablue | 1.4758 | 1.4535 | -1.512% |
| earley-boyer | 1.1494 | 1.1434 | -0.521% |
| gbemu | 9.6591 | 9.3291 | -3.417% |
| mandreel | 61.0618 | 58.7323 | -3.815% |
| navier-stokes | 2.1365 | 1.9846 | -7.110% |
| pdfjs | 3.7484 | 3.6413 | -2.859% |
| raytrace | 1.5275 | 1.4971 | -1.991% |
| regexp | 4.4433 | 4.4205 | -0.513% |
| richards | 1.2152 | 1.1988 | -1.345% |
| splay | 4.0157 | 4.0065 | -0.228% |
| typescript | 17.6046 | 17.4501 | -0.877% |
| zlib | 148.0178 | 135.6328 | -8.367% |
| plb-binarytrees | 0.1728 | 0.1720 | -0.475% |
| plb-nbody | 0.4191 | 0.4125 | -1.559% |
| plb-spectral-norm | 0.3849 | 0.3745 | -2.713% |
| page | 0.3386 | 0.3380 | -0.188% |
| startup | 0.0261 | 0.0261 | +0.041% |

## Page, preparation and remaining costs

Final cold page, ready engine runtimes, seven runs: 1.154554 -> 1.153755G instructions.
Page least RSS 63.76 -> 64.12 MiB; median process faults 11,375 -> 11,427.
Sampled CLI private peaks (least of seven, 2ms samples): 61.72 -> 60.68 MiB. Deltas are below the ~3 MiB host RSS noise floor.
Isolated cold-unit page on runtime-loop: 1.269858 -> 1.269637G (-0.017%); cold startup +0.038%.
Warm startup: main/final 26.070/26.080M instructions; least RSS 15.41/16.64 MiB; faults 1201/1210.
Bowser preparation main/final: base 0.933282/0.933678G; typescript 1.351265/1.351625G. Runtime seeded untimed; three runs.
Six setup-subtracted Zoo instruction kernels: -1.35% to -7.59% vs supplied main. Probe SHAs c22e9c6cad6c4f70/5ae3f6276e8c1f41.
QuickJS head-to-head (seven runs, locked CPU 15): page 238/267 ms, RSS 64.5/35.0 MiB, faults 11373/8679; TS preparation 287/247 ms. Timings are descriptive on the shared host.
CLI SHAs main/final 7093ff1356d68339/1359b300b45ab1ef. Raw receipts, proofs and profiles: target/runtime-loop-work/numbers4-*.

## Zoo scores

Three-run medians, original harness, locked CPU 15 on the shared host. Large dispersion; these scores do not establish isolated timing wins.

| Score | Ferroscript | QuickJS-NG | F/Q |
| --- | ---: | ---: | ---: |
| Richards | 1,166 | 904 | 1.29 |
| DeltaBlue | 1,380 | 975 | 1.42 |
| Crypto | 2,307 | 947 | 2.44 |
| RayTrace | 2,340 | 1,675 | 1.40 |
| EarleyBoyer | 6,459 | 2,550 | 2.53 |
| RegExp | 741 | 377 | 1.97 |
| Splay | 4,776 | 2,616 | 1.83 |
| SplayLatency | 4,202 | 7,211 | 0.58 |
| NavierStokes | 5,168 | 1,785 | 2.90 |
| PdfJS | 7,219 | 5,157 | 1.40 |
| Mandreel | 1,103 | 966 | 1.14 |
| MandreelLatency | 8,226 | 5,865 | 1.40 |
| Gameboy | 8,190 | 8,222 | 1.00 |
| CodeLoad | 344 | 18,759 | 0.02 |
| Box2D | 5,300 | 4,798 | 1.10 |
| zlib | 1,476 | 2,238 | 0.66 |
| Typescript | 24,305 | 8,975 | 2.71 |

Direct truthiness-cast trial: helper 688 -> 624 native B and full native text -8 KiB, but fixed-driver instructions flat; discarded before the full matrix.
Splay still spends ~1.7G sampled instructions in two mark-compact routines. Property/call and indexed/typed-array hotspots remain with their owners.
Next: add/pair arithmetic, generated-helper counts across dynamic units and diagnostic shared-memory services; fixed-memory/GC work remains with its owners.
Integration: merged test262/trunk for the current numbers session; retained this lane report.

## Runtime arrays: storage, fixed lengths and boxed holes

| Commit / change | Before G | After G | Isolated |
| --- | ---: | ---: | ---: |
| 73a44634: kind-first GC storage dispatch | 238.576948 | 238.411141 | -0.069% |
| 7cdff362: attached fixed-buffer lengths | 238.411141 | 238.396053 | -0.006% |
| ab3df377: boxed Array hole cast branches | 238.396053 | 238.374228 | -0.009% |

Lane-only 238.576948→238.374228G (-0.085%); Gameboy -1.676%, PdfJS -0.885%.
Release vs frozen main 265.814629→234.899562G (-11.630%), including inherited changes.
Native text unchanged; +72 core Wasm B / +32 cwasm B; no new guest state. No RSS win.
473 library tests and both 16-variant tier 0 corpora pass; no Test262 runner invoked.
Entry instrumentation covers 19/20 cases; dynamic-unit entries remain lower bounds.
[Runtime arrays report](runtime-arrays.md) has the matrix, top 50 with entry bounds, memory/preparation numbers and refreshed Zoo scores.
