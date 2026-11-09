# Numeric runtime performance

Isolated fixed-work matrix: **249.521904 -> 247.559266G instructions (-0.7866%)**.
Final release vs supplied main: **265.808368 -> 244.060988G (-8.182%)**; includes integrator merges and other lanes.
Isolated native runtime text: **8,572,928 -> 8,572,928 B**; no RSS win established.

| Commit | Change | Isolated effect |
| --- | --- | --- |
| 8402425a | retain successful Number casts in boxed pair helpers | matrix -0.7565%; nbody -3.51%, spectral norm -8.13%; 16–47 instructions/pair |
| 0dd4a8f9 | pair/mask drivers and diagnostic boxing bins | known-count fixture: 4,000 negative boxes, 2,000 positive pool hits |
| c5ba3884 | runtime ToInt32 magnitude guard | matrix -0.0303%; 1–2 instructions/ordinary bitwise op; native text +4 KiB |

Pair helper `fs_pair_add_rn_split`: 640 -> 584 native bytes; aggregate text of 19 matched initial units -24 KiB (portable units +2,804 B). Cast results stay in f64 locals; misses use the original coercion fallback.
Rejected broader OR identity reuse: unchanged masks save ~33 instructions, changed masks cost 3; matrix +0.0075%.
Rejected inlined pair-guard trial: matrix +0.0012%; no measured benefit.
Seven-run guard repeats: Zlib -0.0463%, Richards -0.0700%, page -0.1954%; startup -0.1029%. The first warm-page increase was not reproducible. A seven-run isolated cold-page repeat costs +0.218% instructions.

## Current session

`fa3ac4ad`: IEEE magnitude truthiness rejects both zeros and every NaN; infinities remain true. It saves one instruction per Number branch (setup-subtracted micro: 21.205 -> 20.999M, -0.97%). Both whole-module configurations pass expanded subnormal/finite/infinite/NaN payload coverage.
Fixed-work matrix: 247.560189 -> 247.524539G (-0.0144%). Runtime text: 8,572,928 -> 8,552,448 B; truthiness helper 688 -> 680 B. Initial warm page +0.99%; seven later fixed-cache repeats 450.846 -> 450.024M (-0.18%), so no page speedup claim. Startup repeats 27.119046 -> 27.119331M. Receipts: `target/runtime-loop-work/numbers7-*`.

Diagnostic zero/one bins validate against a fixed fixture: 2,000 zeros, 2,000 ones, 10,000 positive pool hits. Matrix counts (19/20; spectral-norm diagnostic lacks SharedArrayBuffer): Number boxes 302,621,895, +zero 41,299,012 (13.65%), one 5,097,279; int32 boxes 32,752,223, zero 8,492,704 (25.93%), one 3,670,629. A dedicated zero guard now has measured reuse to justify a trial. Uncounted loop reports explicitly say entries were not collected.

Addition coercion is outlined after the existing Number/string dispatch: matrix 247.524539 -> 246.346191G (-0.4761%); Zlib -0.8166%, GBEmu -0.3619%, PdfJS -0.3643%, Splay -0.2538%; nbody/spectral-norm unchanged. Generic string addition saves 42 instructions/op (-4.07%); object-wrapper addition costs 17 (+0.76%). Number-add micro unchanged. Native text +4 KiB. Keeping only Number dispatch gave -0.591% overall but +1.16% spectral-norm through inlining, so that trial was rejected. Both addition regression configurations and the exact threshold-2 encode-checked corpus pass. The retained string path still reserves the original 160-byte frame; no frame-size win is claimed.

Range-guarded direct zero reuse: 246.346191 -> 245.747964G (-0.2428%); Zlib -0.242%, binarytrees -0.40%; nbody +0.18%, spectral-norm +0.41% from small nonzero checks. Micro zero hits save 20 instructions/Number and 7/int32; large/negative Number misses are unchanged. Native text +16 KiB, reaching the session baseline's 8,572,928 B. The measured runtime reuses its existing zero root (global count unchanged); other modules add at most one fixed immutable root. No allocation-traffic reduction: zero already came from the pool. Earlier all-value and Number-only front guards achieved only -0.117% and -0.110%. Direct CLI signed-zero/NaN/wrapper boxing regression passes with encoding cross-checks; focused threshold-2 corpus passes.

Converted bitwise operands now read Number payloads directly: 245.747964 -> 245.540931G (-0.08425%); Zlib -0.1381%, Mandreel -0.0179%; native text -4 KiB. Binary string/wrapper coercions save 52 instructions/op; ordinary Number binary operations are unchanged. Numeric bit-not saves two; coerced bit-not costs one. No new allocation, copy or retained root. Final focused JS variants: 14/14; library: 473 pass, 22 ignored. Exact encode-checked threshold-2 corpus: 14 variants, 96 interpreter entries, 56 compilations; independent inf corpus: 14 variants, zero regressions.

Independent workload/profile caches corroborate the batch: 247.569048 -> 245.545315G (-0.81744%); startup 26.885501 -> 26.870158M (-0.057%). Runtime initialization is untimed and seeded separately in every cache; profiler configuration is primed too. Earlier shared-cache startup counts drifted after additional priming; the cause is not fully attributed, so the final comparisons control cache state explicitly. Runtime Wasm/native text, 20 unit Wasm files and 38 native text sections match fast/release byte for byte.

## Validation and method

Run `scripts/runtime-loop.sh --label LABEL --reps 3`: 20 fixed workloads (15 Zoo files/17 scores, three PLB kernels, page/startup), ready runtimes/primed units, CPUs 20–29.
Exact process counters compare matching host profiles; guest self instructions are sampling estimates. Slow wall/score runs use locked cores on the shared host.
Runtime-loop/release runtime Wasm/native text, all 20 unit Wasm files and 38 unit native text sections match byte for byte. Fast builds 61–112 s, release CLI 158 s, excluding shared-slot queues.
473 library tests pass (22 ignored). 14 whole-module variants pass across both compiler configurations, covering pairs, coercion, BigInt, signed zero and int32 boundaries.
Focused encode-checked threshold-2 corpus: six variants, 44 interpreter entries, 30 compilations, zero failures.
Six independent threshold-inf variants and final direct CLI regressions pass. No Test262 runner invoked.
An incorrectly positioned Rust filter selected unrelated ignored diagnostics with missing-input failures; the corrected exact selections pass.
No new guest allocations, copies, retained roots/capacities, host crossings, ABI or unit-format change. Diagnostic bins add three globals (24 B) and predicates only to counted artifacts.

## Top 50 helpers, final release

Self samples include inlining. Entries cover 19/20 workloads; dynamic-unit-local helpers are uninstrumented. Counts are lower bounds, instructions/entry upper estimates.
Diagnostic spectral-norm lacks SharedArrayBuffer; the normal CLI workload passes.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 8.57% | 18,537,091,964 | >=0 | N/A |
| fs_get_numeric_index | 8.55% | 18,477,796,894 | >=114,759,048 | <=161.0 |
| get_variable | 5.90% | 12,756,731,994 | >=144,864,509 | <=88.1 |
| fs_bit_or | 3.46% | 7,482,820,714 | >=75,327,183 | <=99.3 |
| fs_read_named_property_at | 3.04% | 6,579,774,973 | >=97,411,802 | <=67.5 |
| fs_box_number | 2.84% | 6,144,069,483 | >=302,621,595 | <=20.3 |
| get_property_or_array_value | 2.84% | 6,133,209,403 | >=44,473,725 | <=137.9 |
| fs_typedarray_set_f64_fast | 2.80% | 6,048,809,071 | >=80,619,234 | <=75.0 |
| fs_set_numeric_number | 2.37% | 5,132,951,004 | >=71,374,051 | <=71.9 |
| fs_set_numeric_index | 2.07% | 4,481,601,066 | >=53,018,869 | <=84.5 |
| fs_element_split_index | 1.90% | 4,098,645,175 | >=37,331,855 | <=109.8 |
| add | 1.70% | 3,682,210,847 | >=65,260,888 | <=56.4 |
| fs_typedarray_get_f64_fast | 1.58% | 3,408,481,657 | >=45,024,048 | <=75.7 |
| cast_ref_to_i32_bool | 1.13% | 2,439,421,380 | >=86,450,107 | <=28.2 |
| set_property_value_at | 1.11% | 2,398,935,565 | >=24,326,116 | <=98.6 |
| fs_pair_add_rn_split | 0.83% | 1,795,460,826 | >=44,238,883 | <=40.6 |
| fs_lazy_value | 0.83% | 1,795,118,957 | >=18,910,295 | <=94.9 |
| fs_bit_shl | 0.76% | 1,652,739,409 | >=14,426,851 | <=114.6 |
| fs_read_method_at | 0.70% | 1,516,864,910 | >=16,802,249 | <=90.3 |
| fs_call_scalar1_split | 0.65% | 1,410,307,376 | >=12,727,248 | <=110.8 |
| fs_property_split_at | 0.56% | 1,213,498,237 | >=18,123,537 | <=67.0 |
| set_property_or_array_value | 0.53% | 1,149,995,158 | >=11,528,951 | <=99.7 |
| loose_equal | 0.53% | 1,146,437,868 | >=16,154,312 | <=71.0 |
| fs_string_write | 0.47% | 1,008,374,476 | >=2,895,473 | <=348.3 |
| fs_is_uint8array | 0.45% | 974,693,830 | >=51,112,863 | <=19.1 |
| fs_pair_add_ln_split | 0.44% | 953,356,048 | >=14,994,211 | <=63.6 |
| fs_bit_ushr | 0.42% | 909,018,302 | >=13,325,058 | <=68.2 |
| fs_pair_add_ns_split | 0.42% | 899,059,708 | >=13,779,647 | <=65.2 |
| set_property_value_miss | 0.41% | 893,205,221 | >=6,755,024 | <=132.2 |
| fs_read_named_property_miss | 0.35% | 760,787,842 | >=7,087,262 | <=107.3 |
| fs_call_scalar1 | 0.35% | 748,353,985 | >=5,950,602 | <=125.8 |
| fs_call_scalar0 | 0.35% | 747,231,380 | >=7,128,444 | <=104.8 |
| fs_pair_local_box | 0.32% | 696,963,371 | >=12,513,484 | <=55.7 |
| fs_lazy_box | 0.31% | 672,074,435 | >=17,760,132 | <=37.8 |
| fs_bit_and | 0.30% | 638,379,568 | >=8,577,745 | <=74.4 |
| ToNumber | 0.28% | 599,044,196 | >=7,725,038 | <=77.5 |
| ToNumeric | 0.27% | 593,456,318 | >=12,208,953 | <=48.6 |
| fs_pair_add_rr_split | 0.26% | 554,716,230 | >=14,548,790 | <=38.1 |
| fs_bitwise | 0.24% | 514,230,715 | >=3,786,053 | <=135.8 |
| strict_equal | 0.23% | 496,713,875 | >=4,980,556 | <=99.7 |
| is_null_or_undefined | 0.21% | 457,776,986 | >=58,714,981 | <=7.8 |
| sub | 0.21% | 453,741,245 | >=5,080,452 | <=89.3 |
| fs_get_property_value_walk | 0.21% | 444,384,253 | >=1,167,538 | <=380.6 |
| fs_call_scalar3 | 0.18% | 386,445,270 | >=1,365,859 | <=282.9 |
| fs_pair_mul_rr_split | 0.17% | 362,644,395 | >=4,150,911 | <=87.4 |
| fs_string_concat | 0.16% | 355,331,917 | >=1,612,503 | <=220.4 |
| fs_call_scalar2 | 0.16% | 347,516,617 | >=3,267,792 | <=106.3 |
| fs_call_scalar | 0.16% | 343,179,651 | >=32,320,896 | <=10.6 |
| fs_local_string_method_at | 0.16% | 338,199,449 | >=3,844,858 | <=88.0 |
| ToPrimitive | 0.15% | 325,374,880 | >=7,412,930 | <=43.9 |

## Fixed-work instructions

| Workload | Main G | Release G | Isolated batch |
| --- | ---: | ---: | ---: |
| box2d | 1.9402 | 1.8655 | -1.088% |
| code-load | 5.3267 | 5.3245 | -0.003% |
| crypto | 1.1448 | 0.9154 | -0.377% |
| deltablue | 1.4758 | 1.4543 | +0.000% |
| earley-boyer | 1.1494 | 1.1387 | -0.001% |
| gbemu | 9.6591 | 9.0734 | -0.109% |
| mandreel | 61.0618 | 56.6814 | -1.227% |
| navier-stokes | 2.1365 | 1.9259 | -2.736% |
| pdfjs | 3.7484 | 3.6031 | -0.243% |
| raytrace | 1.5275 | 1.4773 | -0.337% |
| regexp | 4.4433 | 4.3930 | -0.065% |
| richards | 1.2152 | 1.1974 | -0.070% |
| splay | 4.0157 | 4.1886 | -0.507% |
| typescript | 17.6046 | 17.5769 | -0.034% |
| zlib | 148.0178 | 131.9815 | -0.807% |
| plb-binarytrees | 0.1728 | 0.1554 | -0.001% |
| plb-nbody | 0.4191 | 0.3982 | -3.509% |
| plb-spectral-norm | 0.3849 | 0.3426 | -8.126% |
| page | 0.3386 | 0.3419 | +1.133% |
| startup | 0.0261 | 0.0262 | -0.041% |

## Page, memory, startup and remaining costs

Bowser base preparation (ready runtime, three runs): 0.933302 -> 0.933453G; target faults 9,232 -> 9,242; least RSS 60.27 -> 59.70 MiB.
Bowser typescript preparation (ready runtime, three runs): 1.351081 -> 1.351358G; target faults 14,933 -> 14,953; least RSS 81.07 -> 78.69 MiB.
Warm startup, nine direct-RSS runs, supplied main/release: 15.50/16.46 MiB; faults 1,200/1,199.
Isolated batch, cold units: page 1.264891 -> 1.267646G; median faults 11,598 -> 11,599; least RSS 65.47 -> 66.22 MiB; least sampled private 62.89 -> 64.21 MiB.
Release vs supplied main, cold units: page 1.154567 -> 1.153407G; median faults 11,379 -> 11,402; least RSS 62.93 -> 64.16 MiB; least sampled private 60.82 -> 62.12 MiB.
Seven matched runs, locked CPU 15: page Ferroscript/QuickJS 160/184 ms, RSS 64.1/35.0 MiB, faults 11,397/8,680. Shared-host timing describes this run only.
Diagnostic small-negative boxes: 689,817; potential avoided allocation traffic 15.8 MiB, before any guard overhead. This is traffic, not peak/live memory.
Warm startup main/release 26.070/26.163M instructions. Isolated 26.859/26.848M.
Number type guards still materialize boolean results and load type metadata; `br_on_cast` avoids the later cast but does not fuse the initial type-test branches.
Small-negative cases are only 0.206% of counted boxing calls; a check on every box is not justified. No expanded pool.
Five of six setup-subtracted Zoo kernels improve vs supplied main; Splay is +6.97% (isolated batch -0.51%). The supplied-main comparison includes other merged lanes; the isolated numeric batch improves Splay.
The emitted hot conversion still checks for traps after its magnitude guard already excludes them; assess Wasmtime range proofs and type-branch fusion in another lane. No Wasmtime edits here. RSS/fault gaps remain.
Receipts/profiles: target/runtime-loop-work/numbers6-*; frozen main CLI SHA 7093ff1356d68339, final e76497a477c6d3e3.

## Zoo scores

Three-run medians on locked CPU 14; Ferroscript max/min reaches 4.94x (Navier) and 3.41x (RegExp). CPU-15 repeats: Navier F/Q 5,617/1,779; RegExp 782/367. No isolated wall-score claims.

| Score | Ferroscript | QuickJS-NG | F/Q |
| --- | ---: | ---: | ---: |
| Richards | 2,079 | 1,192 | 1.74 |
| DeltaBlue | 2,013 | 1,167 | 1.72 |
| Crypto | 2,426 | 1,101 | 2.20 |
| RayTrace | 3,840 | 2,361 | 1.63 |
| EarleyBoyer | 6,612 | 2,442 | 2.71 |
| RegExp | 275 | 381 | 0.72 |
| Splay | 3,944 | 2,752 | 1.43 |
| SplayLatency | 4,194 | 5,563 | 0.75 |
| NavierStokes | 1,272 | 1,287 | 0.99 |
| PdfJS | 5,563 | 4,073 | 1.37 |
| Mandreel | 703 | 702 | 1.00 |
| MandreelLatency | 5,949 | 4,381 | 1.36 |
| Gameboy | 4,416 | 5,943 | 0.74 |
| CodeLoad | 322 | 17,122 | 0.02 |
| Box2D | 5,508 | 5,044 | 1.09 |
| zlib | 2,119 | 2,034 | 1.04 |
| Typescript | 21,437 | 12,947 | 1.66 |
