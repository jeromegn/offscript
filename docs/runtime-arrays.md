# Runtime arrays lane

Requested merge: 08d456f8. Release CLI fb4dc495e40ccbf1; frozen main CLI 7093ff1356d68339, probe a11343bd9b4fa00e. Ready runtimes; matching fixed drivers, CPUs 20–29, three release/main counts. Wall samples use leased CPU 14; host is shared.

| Commit | Change | Isolated result |
| --- | --- | --- |
| 205e1406 | Mixed Array Number stores and fixed byte-view extent regressions | Both pass baseline |
| ee1055b7 | One unsigned end check for fixed GC byte views | Three fewer instructions/access |

Construction bounds the immutable offset + byte length by i32::MAX, so the sum cannot wrap. Validate the whole view after a shrink; preserve index checks and general tracking/detached/other-storage fallbacks. No new allocations, copies, fields, caches, roots, retention, crossings or unit format.

200k-operation micros: byte reads -0.242–0.258%, writes -0.266%; other representations within 0.003%. Own matrix 235.747466→235.742802G (-0.00198%, flat); Gameboy -0.1252%, PdfJS -0.0816%. Get/set native sizes 1,871/4,240→1,852/4,224 B; raw Wasm -14 B. Core text 8,577,024 B and cwasm 12,259,952 B unchanged. Nine native packages and four shared units match loop/release byte for byte.

474 library tests pass (22 ignored); 12 default/unoptimized module variants pass. Encode-checked threshold-2 corpus: four variants, 26 entries, 10 compilations, zero failures; independent-inf: four variants pass. All 20 release/main source hashes and outputs match. agents.py check passes. No Test262 runner/suite was invoked.

Rejected boxed-cell stores: mixed-store micros -5.4%, but inline/normal helper variants raise the matrix 0.1822/0.1856%. Three extra saved/restored registers predict ~428M extra instructions from 71.4M setter entries; observed +430M. Typed controls rise 0.5–0.9%; tail calls are also inlined. Discarded all variants; setter unchanged. Early uncommitted local/block-result forms failed Wasm validation; nullable/call forms validated.

## Release versus supplied main

Total 265.809213→232.219009G (-12.637%), including inherited trunk changes. This is not the isolated byte-view gain.

| Workload | Main G | Release G | Delta |
| --- | ---: | ---: | ---: |
| box2d | 1.940239 | 1.883269 | -2.936% |
| code-load | 5.326820 | 5.357150 | +0.569% |
| crypto | 1.144724 | 0.914179 | -20.140% |
| deltablue | 1.475798 | 1.453634 | -1.502% |
| earley-boyer | 1.149365 | 1.137704 | -1.015% |
| gbemu | 9.659102 | 8.769216 | -9.213% |
| mandreel | 61.061849 | 52.365113 | -14.243% |
| navier-stokes | 2.136536 | 1.955458 | -8.475% |
| pdfjs | 3.748428 | 3.530773 | -5.807% |
| raytrace | 1.527493 | 1.481817 | -2.990% |
| regexp | 4.443290 | 4.365488 | -1.751% |
| richards | 1.215175 | 1.197461 | -1.458% |
| splay | 4.015655 | 4.148447 | +3.307% |
| typescript | 17.604641 | 17.563691 | -0.233% |
| zlib | 148.016012 | 124.790498 | -15.691% |
| plb-binarytrees | 0.172822 | 0.153642 | -11.098% |
| plb-nbody | 0.419077 | 0.411103 | -1.903% |
| plb-spectral-norm | 0.384929 | 0.372075 | -3.339% |
| page | 0.341189 | 0.342160 | +0.285% |
| startup | 0.026070 | 0.026131 | +0.237% |

Page is noisy: nine alternating release/main runs give 343.657→337.615M (-1.758%). Nine isolated before/after pairs on leased CPU 15 give 446.133→445.544M (-0.132%); cycles 206.887→206.855M (flat). No causal wall/cycle gain is claimed.

## Preparation and memory

Cold units/ready runtime, five alternating page/startup repeats; warm startup seven, Bowser three. Faults/RSS use child rusage. RSS is the least; private dirty peaks sampled at 2 ms are approximate. Differences under 3 MiB are host noise. No RSS win established; isolated code/guest layouts are unchanged.

| Workload | Instructions G main→release | Faults main→release | Peak RSS MiB main→release |
| --- | ---: | ---: | ---: |
| Cold page | 1.149847→1.152814 | 11,267→11,268 | 61.1→65.3 |
| Cold startup | 0.101175→0.101799 | 2,850→2,827 | 38.3→41.6 |
| Warm startup | 0.026242→0.026301 | 1,098→1,114 | 21.2→19.4 |
| Bowser base | 0.933355→0.933336 | 9,971→9,948 | 57.3→58.7 |
| Bowser TypeScript | 1.351354→1.351094 | 17,220→17,156 | 79.2→80.0 |

Cold-page private dirty: 40.668→40.977 MiB. Cold-startup RSS is 3.4 MiB higher than frozen main; whole-branch deltas include the merge.

## Top 50 runtime helpers

Sampled self instructions, including inlining effects. Logical entry counts are lower bounds: diagnostic SharedArrayBuffer support omits spectral-norm, and dynamic-unit entries are uninstrumented. Counted original Wasm SHA matches release exactly.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_get_numeric_index | 9.62% | 19,623,402,100 | >=114,645,800 | <=171.2 |
| fs_element_int32_index | 6.87% | 14,008,929,725 | >=0 | N/A |
| get_variable | 4.64% | 9,463,540,601 | >=144,864,515 | <=65.3 |
| fs_set_numeric_index | 3.73% | 7,601,345,199 | >=53,018,850 | <=143.4 |
| fs_bit_or | 3.69% | 7,520,652,559 | >=75,327,183 | <=99.8 |
| get_property_or_array_value | 3.15% | 6,421,768,542 | >=44,473,716 | <=144.4 |
| fs_box_number | 3.03% | 6,188,048,517 | >=302,621,811 | <=20.4 |
| fs_read_named_property_at | 2.80% | 5,719,675,022 | >=97,411,799 | <=58.7 |
| fs_set_numeric_number | 2.73% | 5,571,174,550 | >=71,374,118 | <=78.1 |
| fs_element_split_index | 1.80% | 3,676,071,127 | >=37,331,818 | <=98.5 |
| add | 1.77% | 3,609,769,000 | >=65,260,888 | <=55.3 |
| cast_ref_to_i32_bool | 1.22% | 2,486,708,229 | >=86,450,099 | <=28.8 |
| set_property_value_at | 1.19% | 2,428,642,241 | >=24,326,105 | <=99.8 |
| fs_pair_add_rn_split | 1.07% | 2,191,421,248 | >=44,238,883 | <=49.5 |
| fs_read_method_at | 0.85% | 1,725,619,868 | >=16,802,257 | <=102.7 |
| fs_call_scalar1_split | 0.75% | 1,533,394,356 | >=12,727,247 | <=120.5 |
| fs_bit_shl | 0.73% | 1,496,796,343 | >=14,426,851 | <=103.8 |
| fs_is_uint8array | 0.60% | 1,233,164,050 | >=51,112,863 | <=24.1 |
| loose_equal | 0.59% | 1,195,161,986 | >=16,154,314 | <=74.0 |
| fs_string_write | 0.57% | 1,164,643,166 | >=2,895,472 | <=402.2 |
| set_property_or_array_value | 0.57% | 1,161,395,692 | >=11,528,948 | <=100.7 |
| fs_property_split_at | 0.55% | 1,117,680,555 | >=18,123,506 | <=61.7 |
| set_property_value_miss | 0.54% | 1,103,777,074 | >=6,755,023 | <=163.4 |
| fs_pair_add_ns_split | 0.49% | 996,538,390 | >=13,779,647 | <=72.3 |
| fs_lazy_value | 0.49% | 995,836,246 | >=18,910,303 | <=52.7 |
| fs_call_scalar0 | 0.48% | 971,146,751 | >=7,128,444 | <=136.2 |
| fs_bit_ushr | 0.47% | 953,467,132 | >=13,325,058 | <=71.6 |
| fs_call_scalar1 | 0.43% | 871,459,828 | >=5,950,602 | <=146.4 |
| fs_read_named_property_miss | 0.39% | 795,875,302 | >=7,087,253 | <=112.3 |
| fs_pair_add_ln_split | 0.38% | 773,651,068 | >=14,994,211 | <=51.6 |
| fs_lazy_box | 0.37% | 756,310,884 | >=17,760,140 | <=42.6 |
| fs_typedarray_get_f64_fast | 0.36% | 735,084,525 | >=5,227,582 | <=140.6 |
| fs_pair_add_rr_split | 0.35% | 711,728,758 | >=14,548,790 | <=48.9 |
| fs_pair_local_box | 0.35% | 707,672,723 | >=12,513,455 | <=56.6 |
| fs_bit_and | 0.31% | 637,109,720 | >=8,577,725 | <=74.3 |
| is_null_or_undefined | 0.26% | 526,102,093 | >=58,714,969 | <=9.0 |
| ToNumeric | 0.25% | 514,703,392 | >=12,209,099 | <=42.2 |
| fs_call_scalar3 | 0.24% | 499,820,847 | >=1,365,859 | <=365.9 |
| fs_call_scalar2 | 0.24% | 491,304,134 | >=3,267,792 | <=150.3 |
| fs_pair_add_nr_split | 0.24% | 490,762,260 | >=12,738,732 | <=38.5 |
| fs_get_property_value_walk | 0.23% | 475,454,228 | >=1,167,537 | <=407.2 |
| fs_bitwise | 0.23% | 468,393,867 | >=3,786,053 | <=123.7 |
| ToPrimitive | 0.22% | 445,765,422 | >=7,412,930 | <=60.1 |
| ToNumber | 0.21% | 432,678,863 | >=7,725,038 | <=56.0 |
| less_than | 0.21% | 421,498,537 | >=6,883,679 | <=61.2 |
| sub | 0.19% | 389,773,880 | >=5,080,452 | <=76.7 |
| fs_string_concat | 0.18% | 364,895,068 | >=1,612,503 | <=226.3 |
| fs_pair_mul_rr_split | 0.17% | 355,644,913 | >=4,150,911 | <=85.7 |
| fs_pair_add_lr_split | 0.17% | 341,355,950 | >=10,044,758 | <=34.0 |
| fs_call_scalar | 0.16% | 330,612,090 | >=32,320,895 | <=10.2 |

## QuickJS-NG head-to-head

Three-run wall medians and least RSS, ready runtimes/cold units on leased CPU 14. Load-sensitive, not an isolated lane comparison. The planned two-repetition Zoo sweep could not obtain a quiet core before the 06:30 cutoff.

| Workload | Wall s F/Q | RSS MiB F/Q | Faults F/Q |
| --- | ---: | ---: | ---: |
| prepare print(0) | 0.013/0.002 | 30.6/3.4 | 1,578/259 |
| prepare base.js | 0.169/0.156 | 60.1/35.0 | 9,952/8,631 |
| prepare typescript.js | 0.200/0.240 | 81.3/66.1 | 16,972/16,665 |
| page (prepare + run) | 0.153/0.169 | 64.2/35.0 | 11,388/8,680 |

Timed Zoo scores were not obtained: both designated quiet cores remained leased. The queued run was stopped before execution. All 15 fixed-work Zoo drivers (17 scores) are covered by the three-run instruction matrix above.

Remaining: RSS/fault gap versus QuickJS; indexed reads dominate. Preserve cold allocation boundaries in a future codegen investigation: native before/trial disassemblies prove three extra saved registers. Seven-run isolated repeats: Splay +0.0003%, CodeLoad +0.1774% (over 99% host/compiler work, zero calls to either changed helper). Retain that cost; no causal compiler attribution was established. Receipts: target/runtime-loop-work/arrays-s9-*; target/arrays-s9-{final-memory,final-prepare,page-quiet,page-release,final-vsq,final-zoo}; native/micro logs under target/arrays-s9-*.
