# Runtime performance lane

## Iteration and measurement

`scripts/runtime-loop.sh --label NAME` builds the runtime-loop profile through the
`agent-cargo.sh rustc` passthrough, holding the standard shared build slot and
memory/CPU limits. `--build-only --release` builds the release CLI. Neither changes
the protected wrapper or compiler environment. Cold profiles compile dependencies;
helper edits reuse them. Runtime Wasm and native text match release byte for byte.

The matrix covers 15 Zoo scripts (17 scores, including two latency scores), PLB
binarytrees(10), nbody(10000), spectral-norm(100), a tiered page and print(0).
Zoo uses fixed calls, including the six instruction-gate iteration counts.
Runtime preparation and script/native cache priming are untimed per binary/config.
The historical main CLI predates `precompile`, so it uses an untimed private-cache
priming run instead. Each build is snapshotted; caches and raw data live in
`target/runtime-loop-work/LABEL/` until explicitly removed after review.

Workloads run concurrently, one per CPU 20–29, on the shared host. Exact process
instructions use perf stat; guest/helper self instructions use actual periods from
997-Hz instruction-event samples and perf maps. Eight-page recording buffers avoid
the host shared perf mlock limit. Fixed-period 100k/1M pilot profiles throttled and
are discarded. The accepted matrix samples total 285.206G vs exact 284.598G (+0.21%).
Calls and instructions/call require separate instrumentation; sampling cannot supply
them and the table explicitly marks them unavailable. No wall/cycle claim is made.

## Current top 50 (allocation batch, 20 workloads)

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_element_split_index | 7.88% | 19,479,413,172 | N/A | N/A |
| fs_typedarray_get_f64_fast | 7.53% | 18,618,385,834 | N/A | N/A |
| fs_get_numeric_index | 5.31% | 13,128,429,026 | N/A | N/A |
| get_variable | 4.58% | 11,327,893,501 | N/A | N/A |
| fs_bit_or | 3.78% | 9,351,999,480 | N/A | N/A |
| get_property_or_array_value | 3.13% | 7,748,180,849 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.11% | 7,688,764,586 | N/A | N/A |
| fs_box_number | 2.89% | 7,139,207,122 | N/A | N/A |
| fs_read_named_property_at | 2.82% | 6,964,177,357 | N/A | N/A |
| fs_set_numeric_index | 2.19% | 5,408,614,293 | N/A | N/A |
| fs_call_scalar_split | 1.83% | 4,522,586,861 | N/A | N/A |
| fs_set_numeric_number | 1.83% | 4,518,966,725 | N/A | N/A |
| cast_ref_to_i32_bool | 1.77% | 4,381,060,709 | N/A | N/A |
| add | 1.67% | 4,132,534,396 | N/A | N/A |
| set_property_value_at | 0.99% | 2,441,056,468 | N/A | N/A |
| fs_pair_add_rn_split | 0.70% | 1,725,302,756 | N/A | N/A |
| fs_lazy_value | 0.64% | 1,593,231,293 | N/A | N/A |
| fs_read_method_at | 0.62% | 1,526,525,935 | N/A | N/A |
| fs_bit_shl | 0.59% | 1,452,140,490 | N/A | N/A |
| fs_string_write | 0.57% | 1,420,909,087 | N/A | N/A |
| fs_pair_add_ns_split | 0.55% | 1,364,803,175 | N/A | N/A |
| fs_property_split_at | 0.51% | 1,261,841,738 | N/A | N/A |
| fs_bit_ushr | 0.50% | 1,246,419,348 | N/A | N/A |
| set_property_or_array_value | 0.46% | 1,136,727,264 | N/A | N/A |
| is_null_or_undefined | 0.45% | 1,111,036,845 | N/A | N/A |
| fs_call_scalar0 | 0.38% | 936,009,637 | N/A | N/A |
| set_property_value_miss | 0.38% | 930,560,881 | N/A | N/A |
| loose_equal | 0.38% | 930,328,992 | N/A | N/A |
| fs_call_scalar1 | 0.35% | 871,321,362 | N/A | N/A |
| fs_pair_add_ln_split | 0.32% | 799,007,183 | N/A | N/A |
| fs_pair_add_rr_split | 0.30% | 748,022,023 | N/A | N/A |
| fs_bit_and | 0.30% | 741,634,012 | N/A | N/A |
| fs_pair_local_box | 0.29% | 725,787,354 | N/A | N/A |
| IsLessThan | 0.29% | 704,898,608 | N/A | N/A |
| fs_read_named_property_miss | 0.27% | 668,856,368 | N/A | N/A |
| fs_is_uint8array | 0.26% | 637,824,418 | N/A | N/A |
| fs_lazy_box | 0.25% | 627,073,211 | N/A | N/A |
| fs_set_number_key | 0.24% | 598,423,849 | N/A | N/A |
| ToNumber | 0.23% | 561,447,826 | N/A | N/A |
| fs_call_scalar2 | 0.22% | 540,305,911 | N/A | N/A |
| sub | 0.21% | 529,542,615 | N/A | N/A |
| ToPrimitive | 0.21% | 520,891,005 | N/A | N/A |
| fs_bitwise | 0.20% | 493,744,914 | N/A | N/A |
| fs_pair_add_lr_split | 0.19% | 464,858,488 | N/A | N/A |
| fs_call_scalar3 | 0.19% | 459,655,081 | N/A | N/A |
| strict_equal | 0.18% | 453,055,648 | N/A | N/A |
| fs_get_property_value_walk | 0.16% | 395,469,537 | N/A | N/A |
| ToNumeric | 0.15% | 382,955,667 | N/A | N/A |
| fs_pair_add_nr_split | 0.15% | 375,976,233 | N/A | N/A |
| fs_call_scalar | 0.15% | 364,417,762 | N/A | N/A |

## Fixed-work matrix (numbers batch, historical)

| Workload | Before G | Current G | Change | Main 9ac G |
| --- | ---: | ---: | ---: | ---: |
| box2d | 1.9668 | 1.9498 | -0.86% | 2.0382 |
| code-load | 5.6464 | 5.6563 | +0.17% | 5.4682 |
| crypto | 1.1648 | 1.1467 | -1.56% | 1.2425 |
| deltablue | 1.4823 | 1.4782 | -0.28% | 1.4908 |
| earley-boyer | 1.1689 | 1.1582 | -0.91% | 1.1711 |
| gbemu | 9.8151 | 9.7142 | -1.03% | 10.1140 |
| mandreel | 63.4552 | 61.7269 | -2.72% | 66.9875 |
| navier-stokes | 2.1416 | 2.1251 | -0.77% | 2.2450 |
| pdfjs | 3.9915 | 3.9556 | -0.90% | 3.8936 |
| raytrace | 1.5374 | 1.5301 | -0.47% | 1.5762 |
| regexp | 4.4687 | 4.4616 | -0.16% | 4.4444 |
| richards | 1.2228 | 1.2182 | -0.38% | 1.2903 |
| splay | 4.3878 | 4.3812 | -0.15% | 4.2929 |
| typescript | 17.7584 | 17.7014 | -0.32% | 17.6907 |
| zlib | 159.4909 | 157.6112 | -1.18% | 195.4364 |
| plb-binarytrees | 0.2281 | 0.2265 | -0.72% | 0.2486 |
| plb-nbody | 0.4516 | 0.4457 | -1.32% | 0.5071 |
| plb-spectral-norm | 0.3911 | 0.3863 | -1.23% | 0.7600 |
| page | 0.4390 | 0.4393 | +0.08% | 0.2702 |
| startup | 0.0269 | 0.0270 | +0.07% | 0.0372 |

Main deltas include already-integrated changes; Before -> Current isolates this lane.
Iteration and release emit byte-identical runtime Wasm and native text before/after
boxing. Full release instructions improve 0.85%; iteration improves 0.92%. Boxing's
cold page is 1.155004 -> 1.155108G (+0.009%); faults 11,321 -> 11,288; least RSS
64.4 -> 65.8 MiB (noise, no established resident-memory improvement). Startup is flat.
Preparation vs labelled main probe 8b7618cf: Bowser base 0.8620 -> 0.8649G (+0.33%),
TypeScript 1.2716 -> 1.2764G (+0.37%); faults 9,959 -> 9,987 / 17,157 -> 17,190.
These include other source changes since that old main. Absolute cache paths are
required by rss-measure.py; the earlier relative-path/runtime-compile samples are discarded.

## Running changes and correctness

| Change | Measurement | Status |
| --- | --- | --- |
| Parallel profiling loop | 20 workloads; dedicated cold build 3m52s, helper rebuild 1m02s | committed |
| Signed pool index | process -0.92%; helper 420 -> 373 bytes; runtime text -0.57% | 6cf7fc44 |
| Scope identity first | process -0.27%; repeated Mandreel -1.57%, zlib +0.004%; helper -28 bytes | 8cea1e05 |
| Zero RHS in bitwise OR | process -0.13%; repeated zlib -0.23%; text pages unchanged | 81645693 |
| Ordered Number comparison | process -0.07%; helper 288 -> 87 bytes; Wasm -94 bytes | validated |

The pool uses signed saturation and an unsigned index <256 check. Negative indices,
fractions, non-finite values and negative zero keep the existing fallback. Number
fields are immutable. No new allocations, copies, tables, retained roots or cache
entries are added; allocation traffic and pool size are unchanged. Signed conversion
removes the x86 unsigned 2^31 conversion path; the unchanged raw Wasm size is 1,574,774.

Four focused default/unoptimized whole-module regressions pass. The encode-checked
threshold-2 CLI fixture and independently linked threshold-inf corpus pass. An initial
libtest filter placed before `--` accidentally selected all ignored Rust probes: nine
failed for missing external inputs; the intended threshold-2 corpus passed 4 cases.
Corrected encode-checked threshold-2 Rust corpus: 4 cases, zero failures. No Test262 runner
was invoked. Raw logs and before/after disassembly are under target/runtime-loop-work/.

Scope identity proves the non-null global scope exists, so get_variable skips two
null guards and a narrowing cast before local fallback. Six global/cache/closure
regressions and its 6-case encode-checked threshold-2 selection pass. No state or
allocation was added. OR-zero passes 4 whole-module cases across both variants.
Number operand reuse needs numeric-locals return-contract work owned by hints-v2;
that prototype was discarded. OR-zero only skips a pure RHS conversion. IEEE
comparison orders infinities directly; two Number loads plus NaN checks retain the
internal unordered -1 result. Its 81-pair regression passes both compiler variants;
the combined OR/comparison encode-checked corpus passes 6 cases (zero failures).

Typed-array/direct calls, hinted property reads, compile/eval and native TypeScript
remain with their owning lanes. Boxing, variable lookup and generic bitwise operations
remain sizeable costs. Peak RSS/private-memory improvement is not yet established.

## Allocation batch: latest measurements

See [runtime-alloc.md](runtime-alloc.md) for allocation/layout evidence and limits.
Iteration and release again emit byte-identical runtime Wasm and native text.
Below are exact process instructions; helper values above are sampled estimates.
All workloads have a ready runtime and primed units. The source-cold release page
is measured separately. Baseline is this lane's pre-change binary, not main.

| Workload | Before G | Final G | Change | Main 9ac G | Dynamic allocations before / final |
| --- | ---: | ---: | ---: | ---: | ---: |
| box2d | 1.950202 | 1.950139 | -0.00% | 2.038155 | 1,784,792 / 1,783,917 |
| code-load | 5.648181 | 5.656624 | +0.15% | 5.470322 | N/A |
| crypto | 1.149958 | 1.149706 | -0.02% | 1.242459 | 379,787 / 379,856 |
| deltablue | 1.478470 | 1.477513 | -0.06% | 1.490809 | 215,781 / 213,765 |
| earley-boyer | 1.158297 | 1.156697 | -0.14% | 1.171061 | N/A |
| gbemu | 9.707206 | 9.707409 | +0.00% | 10.114025 | N/A |
| mandreel | 61.618789 | 61.618659 | -0.00% | 66.987481 | N/A |
| navier-stokes | 2.138642 | 2.138566 | -0.00% | 2.244990 | 2,640,529 / 2,640,513 |
| pdfjs | 3.955474 | 3.950201 | -0.13% | 3.893561 | N/A |
| raytrace | 1.530124 | 1.524418 | -0.37% | 1.576246 | 1,661,223 / 1,661,203 |
| regexp | 4.451524 | 4.425991 | -0.57% | 4.444395 | 1,480,966 / 1,480,950 |
| richards | 1.218349 | 1.218282 | -0.01% | 1.290280 | 147,908 / 147,892 |
| splay | 4.381067 | 4.365168 | -0.36% | 4.292880 | 5,182,513 / 5,129,719 |
| typescript | 17.703285 | 17.691509 | -0.07% | 17.690790 | N/A |
| zlib | 157.451425 | 157.440676 | -0.01% | 195.460065 | N/A |
| plb-binarytrees | 0.226466 | 0.207860 | -8.22% | 0.248544 | 347,213 / 347,201 |
| plb-nbody | 0.445838 | 0.445740 | -0.02% | 0.507106 | 736,757 / 736,745 |
| plb-spectral-norm | 0.386264 | 0.386201 | -0.02% | 0.760023 | 10,866 / 10,854 |
| page | 0.443504 | 0.443817 | +0.07% | 0.270256 | 112,969 / 112,690 |
| startup | 0.026938 | 0.026867 | -0.26% | 0.037158 | 6,811 / 6,799 |

Allocation counters normalize a separately instrumented whole module; globals'
constant initializers are excluded, startup functions included. The zero-copy
guard changes no allocations, so the counted capacity policy matches final.
Seven N/A cases have an existing whole-module diagnostic limitation: eval
lowering, dynamic eval, or whole-module Gameboy behavior. Both sides fail alike;
the regular CLI fixed-work execution succeeds for all 20 workloads.

| Optimization | Evidence | Commit |
| --- | --- | --- |
| Reuse a compact shape's matching child | binarytrees instructions -8.21%, Splay -1.09% | 599e1fdb |
| Bulk matching-width copies above four units | 8/16-unit probes -11.5–24.7% | b4af7a75 |
| Count raw helper allocation operators | corrected diagnostic, frozen artifacts supported | c09c0072 |
| Fit four properties in initial storage | 4-field backing allocations 2 -> 1, 88 -> 80 live bytes | 6d776587 |
| Skip zero-length growth copies | 2–8-field construction -0.63–1.30% additional instructions | 1ccdec2e |

Full lib suite: 466 passed, zero failed, 22 ignored; both 8-case filtered tier 0
selections pass (encode-checked threshold 2 and independently linked inf). New
regressions pass default and unoptimized variants. No Test262 was run.

### Release measurements and Zoo scores

Median of three original-suite runs with primed runtime and script units,
alternating frozen main 9ac4339f and the release candidate, CPU 14 under its
measurement lock. Host is shared. Changes include inherited numbers-lane work.

| Zoo score | Main | Candidate | Change |
| --- | ---: | ---: | ---: |
| Richards | 1970 | 2038 | +3.45% |
| DeltaBlue | 1993 | 1900 | -4.67% |
| Crypto | 1363 | 1807 | +32.58% |
| RayTrace | 3583 | 3715 | +3.68% |
| EarleyBoyer | 6439 | 6295 | -2.24% |
| RegExp | 801 | 761 | -4.99% |
| Splay | 4834 | 4990 | +3.23% |
| SplayLatency | 3777 | 3779 | +0.05% |
| NavierStokes | 5290 | 5491 | +3.80% |
| PdfJS | 7377 | 7759 | +5.18% |
| Mandreel | 696 | 1017 | +46.12% |
| MandreelLatency | 5303 | 7693 | +45.07% |
| Gameboy | 6272 | 7212 | +14.99% |
| CodeLoad | 365 | 396 | +8.49% |
| Box2D | 5853 | 6099 | +4.20% |
| zlib | 1553 | 1948 | +25.43% |
| Typescript | 27280 | 27368 | +0.32% |

All 17 scores complete; geometric mean +9.83%; worst change -4.99%.
Scores are secondary wall-time measurements; RegExp and DeltaBlue are close to
the 5% score budget. Fixed-work user instructions remain the primary metric.

Cold tiered page, shared engines/runtime primed, five repetitions under CPU 15's
lock: main 0.203147 s / 1.159920G instructions; release 0.163124 s / 1.151017G.
Correct page output in every run. Separate spawnrss sampling: 65.07 -> 65.16 MiB
peak RSS and 17,213 -> 11,393 faults. These main comparisons include inherited
changes and different host/runtime-loading paths; do not attribute them to allocation
helpers. The isolated iteration-profile before/after comparison is flat: page
RSS 64.92 -> 65.01 MiB, faults 11,580 -> 11,577; sampled private memory
62.50 -> 62.59 MiB. No resident-memory win is established for this batch.
Ordinary release print(0), runtime primed without a distribution directory:
37.306 -> 26.367M instructions; faults 1,211 -> 1,101; least RSS 19.92 -> 17.68
MiB (under the stated 3 MiB noise threshold). No startup regression established.

Large binarytrees(18), 68,332,206 tree objects, two repetitions on CPU 27:
106.3788 -> 97.0720G instructions (-8.75%), about 136 saved per node.

QuickJS head-to-head: seven repetitions on CPU 28, provided harness adapted to
remove wall timing and add perf instructions while the quiet cores were occupied.
Each runtime is primed first; preparation/script units are cold. No wall-time
claim is made from this comparison.

| Workload | Instructions G F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| prepare print(0) | 0.0617 / 0.0020 | 28.0 / 3.5 | 1594 / 260 |
| prepare dom-shim.js | 0.0647 / 0.0046 | 28.5 / 3.5 | 1660 / 294 |
| prepare base.js | 0.9342 / 1.6177 | 57.9 / 35.0 | 9977 / 8631 |
| prepare typescript.js | 1.3520 / 2.2926 | 77.1 / 66.2 | 17185 / 16665 |
| page (prepare + run) | 1.1540 / 1.6591 | 62.5 / 35.1 | 11398 / 8681 |

RSS/fault gaps to QuickJS remain; these helper changes do not achieve the
overnight goal by themselves. See the lane handoff for bounded literal-pooling
and joint small-object-layout follow-ups supported by allocation counts.
