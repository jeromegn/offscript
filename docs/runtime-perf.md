# Numeric runtime performance

Session source: `9c4bdb08` (trunk merged; handoff conflict resolved). **No production runtime change retained.**
Commit `77fa3108` adds arithmetic result-identity counters to the diagnostic runtime and fixed-work equality drivers.
Counters run separately from native measurements and never enter ordinary runtime/unit caches. They add 12 fixed i64 globals (96 B) to diagnostic modules only; no allocation or host crossing per measured helper entry.

## Measured decisions

| Prototype | Matrix instructions | Decision |
| --- | ---: | --- |
| Current source baseline | 221.748771G | 20 fixed workloads |
| Sequential loose-equality kind dispatch | 221.762491G (+0.0062%) | removed |
| Reuse left Number after exact-bit addition | 221.747519G (-0.0006%) | removed |

Equality micros save 6–38 instructions on mixed/string/BigInt/symbol cases, but add 2 on common Number/Object cases. Native body grows 5,840 -> 6,096 B and saves/restores another register. No aggregate benefit established.
Addition reuse matches 8,712,947 of 63,650,680 Number pairs (13.69%); 8,659,867 matches occur in zlib. These include existing pool hits: 199.4 MiB is an upper bound on avoided allocation traffic, not a resident-memory saving. The new guard increases the native add body 3,176 -> 3,240 B; whole runtime text stays 8,597,504 B. Benefit is too small to retain.
Baseline general boxing still has at least 200,021,454 fresh boxes, about 4.47 GiB allocation traffic across the matrix, not peak/live memory.
Other identity opportunities are smaller: sub left 2,810/5,080,388; mul left 21,074/318,809; div left 3,538/11,873. Do not add guards without measuring pool-adjusted savings.
The add micros in `numbers9-micro-add` and `numbers9-micro-eval-add` use unboxed pair helpers: entry probe confirms 200,000 pair calls and zero add calls. They cannot validate a change to generic add. Future micros must first prove the edited helper is reached.

## Current top 50 runtime helpers

Fresh profile, precompiled runtime and untimed unit priming, CPUs 20–29, two perf-stat repetitions. Self instructions are sampling estimates; entry counts are from a separate instrumented run. Coverage is 19/20: the diagnostic host lacks SharedArrayBuffer for spectral norm (the CLI passes). Entries are lower bounds, instructions/entry upper estimates; inlining affects attribution.

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_int32_index | 9.32% | 17,613,488,989 | >=0 | N/A |
| fs_get_numeric_index | 4.99% | 9,438,861,723 | >=74,538,969 | <=126.6 |
| add | 3.58% | 6,758,099,575 | >=65,260,888 | <=103.6 |
| fs_typedarray_set_f64_fast | 3.22% | 6,082,335,840 | >=80,619,234 | <=75.4 |
| fs_bit_or | 3.18% | 6,013,611,705 | >=75,327,181 | <=79.8 |
| fs_typedarray_get_f64_fast | 3.17% | 5,993,625,068 | >=82,296,176 | <=72.8 |
| fs_element_split_index | 2.89% | 5,453,549,518 | >=37,331,819 | <=146.1 |
| fs_set_numeric_number | 2.73% | 5,157,545,591 | >=71,374,166 | <=72.3 |
| get_property_or_array_value | 2.54% | 4,797,592,123 | >=44,473,731 | <=107.9 |
| fs_set_numeric_index | 2.01% | 3,794,146,905 | >=53,018,850 | <=71.6 |
| fs_box_number | 1.76% | 3,318,160,757 | >=302,621,995 | <=11.0 |
| cast_ref_to_i32_bool | 1.39% | 2,625,281,749 | >=86,450,096 | <=30.4 |
| fs_pair_add_rn_split | 0.92% | 1,737,520,845 | >=44,238,883 | <=39.3 |
| fs_set_property_add_at | 0.82% | 1,545,475,100 | >=4,835,116 | <=319.6 |
| fs_read_method_at | 0.78% | 1,473,529,543 | >=16,802,256 | <=87.7 |
| fs_pair_add_ln_split | 0.68% | 1,288,571,769 | >=14,994,211 | <=85.9 |
| fs_bit_shl | 0.63% | 1,184,384,043 | >=14,426,851 | <=82.1 |
| fs_string_write | 0.61% | 1,158,422,689 | >=2,895,472 | <=400.1 |
| fs_property_split_at | 0.61% | 1,152,465,819 | >=14,334,678 | <=80.4 |
| set_property_or_array_value | 0.57% | 1,075,931,114 | >=11,528,961 | <=93.3 |
| fs_lazy_value | 0.53% | 1,004,511,613 | >=18,910,307 | <=53.1 |
| fs_bit_ushr | 0.53% | 997,163,266 | >=13,325,058 | <=74.8 |
| loose_equal | 0.49% | 932,401,137 | >=16,154,312 | <=57.7 |
| fs_call_scalar1 | 0.46% | 860,418,149 | >=5,391,000 | <=159.6 |
| fs_unit_read_at | 0.43% | 804,748,580 | >=51,903,307 | <=15.5 |
| fs_pair_add_ns_split | 0.42% | 788,271,192 | >=13,779,647 | <=57.2 |
| fs_call_scalar0 | 0.42% | 785,849,668 | >=7,128,443 | <=110.2 |
| fs_read_named_property_miss | 0.40% | 749,848,123 | >=6,627,126 | <=113.1 |
| fs_bit_and | 0.39% | 731,542,046 | >=8,577,725 | <=85.3 |
| ToNumeric | 0.36% | 678,492,746 | >=12,209,172 | <=55.6 |
| fs_read_named_property_at | 0.35% | 665,037,858 | >=22,751,981 | <=29.2 |
| sub | 0.34% | 644,782,874 | >=5,080,452 | <=126.9 |
| fs_pair_greater_than_or_equal_ee_value | 0.31% | 584,842,382 | >=4,373,946 | <=133.7 |
| fs_pair_add_rr_split | 0.30% | 571,720,085 | >=14,548,790 | <=39.3 |
| fs_call_scalar | 0.27% | 506,264,343 | >=19,415,931 | <=26.1 |
| fs_pair_local_box | 0.27% | 505,656,159 | >=12,513,466 | <=40.4 |
| fs_bitwise | 0.26% | 500,414,392 | >=3,786,053 | <=132.2 |
| fs_call_scalar3 | 0.26% | 482,977,452 | >=1,365,859 | <=353.6 |
| fs_lazy_box | 0.24% | 457,574,722 | >=17,760,144 | <=25.8 |
| fs_is_uint8array | 0.22% | 408,011,504 | >=10,892,778 | <=37.5 |
| fs_local_string_method_at | 0.20% | 386,658,572 | >=3,844,858 | <=100.6 |
| fs_get_property_value_walk | 0.20% | 377,548,763 | >=1,167,537 | <=323.4 |
| fs_scalar_fallback | 0.20% | 376,398,290 | >=1,071,765 | <=351.2 |
| strict_equal | 0.20% | 369,261,282 | >=4,980,556 | <=74.1 |
| fs_call_scalar2 | 0.19% | 367,649,888 | >=3,267,688 | <=112.5 |
| fs_pair_add_lr_split | 0.18% | 346,730,566 | >=10,044,758 | <=34.5 |
| fs_regex_write_units | 0.18% | 335,844,036 | >=210,561 | <=1,595.0 |
| fs_read_other_shape_at | 0.18% | 332,286,816 | >=7,453,647 | <=44.6 |
| fs_pair_add_nr_split | 0.17% | 325,764,095 | >=12,738,732 | <=25.6 |
| fs_pair_add_ln_value | 0.17% | 324,402,563 | >=3,389,520 | <=95.7 |

## Fixed workloads

| Workload | Baseline G | Equality prototype | Add prototype |
| --- | ---: | ---: | ---: |
| box2d | 1.7254 | -0.161% | +0.037% |
| code-load | 5.8068 | -0.190% | +0.002% |
| crypto | 0.9112 | -0.004% | +0.007% |
| deltablue | 1.3080 | +0.105% | -0.001% |
| earley-boyer | 1.0614 | -0.000% | -0.001% |
| gbemu | 7.7675 | +0.034% | +0.089% |
| mandreel | 43.1926 | +0.003% | +0.014% |
| navier-stokes | 1.9048 | +0.000% | -0.000% |
| pdfjs | 3.5141 | -0.097% | -0.193% |
| raytrace | 1.4505 | +0.006% | +0.000% |
| regexp | 4.3696 | +0.000% | +0.000% |
| richards | 0.9855 | +0.110% | +0.000% |
| splay | 4.9457 | -0.023% | -0.000% |
| typescript | 17.2281 | +0.081% | +0.001% |
| zlib | 124.2344 | +0.006% | -0.010% |
| plb-binarytrees | 0.1403 | -0.010% | -0.003% |
| plb-nbody | 0.3876 | -0.000% | +0.000% |
| plb-spectral-norm | 0.3379 | +0.002% | -0.000% |
| page | 0.4503 | +0.969% | +0.974% |
| startup | 0.0269 | +0.008% | +0.006% |

Whole-process counters compare identical host profiles. The frozen supplied main remains a release binary; current profiles are runtime-loop builds, so process deltas against it are not comparable. No new main-relative or QuickJS claim is made. Prior session verified runtime-loop/release runtime and initial-unit Wasm/native text match byte for byte.
Startup stays 26.9M instructions. Cold page/unit preparation varies by about 1% between prototypes despite unchanged page helpers; do not interpret this as a numeric speed or memory improvement. No RSS/private-memory reduction established. Both prototypes add no roots, queues, caches, retained capacity or copies; both were removed.

## Correctness and remaining work

Focused whole-module regressions pass in both compiler modes: loose equality and numeric addition, including coercion hooks, identity, aliases, NaN, signed zeros, infinities and subnormals. Encode-checked threshold-2 corpus: six variants, 44 interpreter entries, ten compilations, no failures (addition/equality/OR selection). A separate equality selection passed six variants, 46 entries and 28 compilations. Final independent inf corpus: six variants pass.
A filter before the wrapper's `--` accidentally ran ignored diagnostics with missing required inputs; that run was stopped. Correct exact filters after `--` pass. No Test262 run.
Fresh baseline/runtime code: Wasm 1,575,184 B, native text 8,597,504 B, serialized image 12,286,032 B. Scratch receipts: `target/runtime-loop-work/numbers9-*`.
Next: distinguish unpooled identity hits before retrying box reuse; construct generic-add micros with verified helper entries. Number dispatch still materializes booleans in native code even for br_on_cast guards. Reported to the Wasmtime opportunity list; no Wasmtime edits in this lane.

## Zoo scores

No new shipping-runtime score claim: both guest-code prototypes were discarded. Prior release session's three-run locked-CPU-14 F/Q medians (shared host): Richards 1.35, DeltaBlue 1.37, Crypto 2.41, RayTrace 1.04, EarleyBoyer 2.71, RegExp 2.18, Splay 2.13, SplayLatency 0.75, NavierStokes 2.23, PdfJS 1.44, Mandreel 0.88, MandreelLatency 0.94, Gameboy 1.04, CodeLoad 0.02, Box2D 1.16, zlib 1.02, Typescript 2.29. Historical receipts: `numbers8-zoo14` (max/min noise up to 3.57x).
