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

## Current top 50 (ordered Numbers)

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_typedarray_get_f64_fast | 7.75% | 19,203,197,745 | N/A | N/A |
| get_variable | 7.39% | 18,313,980,989 | N/A | N/A |
| fs_element_split_index | 4.50% | 11,161,265,989 | N/A | N/A |
| fs_get_numeric_index | 4.41% | 10,934,933,208 | N/A | N/A |
| fs_bit_or | 4.03% | 9,986,615,804 | N/A | N/A |
| fs_typedarray_set_f64_fast | 2.93% | 7,265,087,893 | N/A | N/A |
| fs_box_number | 2.77% | 6,871,272,688 | N/A | N/A |
| fs_read_named_property_at | 2.67% | 6,617,090,585 | N/A | N/A |
| get_property_or_array_value | 2.60% | 6,437,954,301 | N/A | N/A |
| cast_ref_to_i32_bool | 1.87% | 4,632,127,226 | N/A | N/A |
| fs_set_numeric_index | 1.72% | 4,272,557,832 | N/A | N/A |
| fs_set_numeric_number | 1.68% | 4,170,250,285 | N/A | N/A |
| fs_call_scalar_split | 1.56% | 3,864,379,179 | N/A | N/A |
| add | 1.45% | 3,592,668,318 | N/A | N/A |
| set_property_value_at | 1.03% | 2,551,525,361 | N/A | N/A |
| fs_pair_add_rn_split | 0.81% | 2,018,934,597 | N/A | N/A |
| fs_lazy_value | 0.74% | 1,839,607,823 | N/A | N/A |
| fs_bit_ushr | 0.58% | 1,441,275,479 | N/A | N/A |
| fs_property_split_at | 0.58% | 1,428,596,111 | N/A | N/A |
| fs_read_method_at | 0.56% | 1,388,408,903 | N/A | N/A |
| fs_string_write | 0.52% | 1,289,933,580 | N/A | N/A |
| fs_bit_shl | 0.50% | 1,228,753,245 | N/A | N/A |
| fs_pair_add_ns_split | 0.44% | 1,081,851,286 | N/A | N/A |
| set_property_or_array_value | 0.43% | 1,069,478,364 | N/A | N/A |
| set_property_value_miss | 0.41% | 1,018,864,853 | N/A | N/A |
| fs_pair_add_ln_split | 0.41% | 1,013,511,387 | N/A | N/A |
| fs_is_uint8array | 0.39% | 962,608,908 | N/A | N/A |
| loose_equal | 0.38% | 945,766,746 | N/A | N/A |
| fs_pair_add_rr_split | 0.37% | 912,442,045 | N/A | N/A |
| fs_pair_local_box | 0.37% | 911,783,276 | N/A | N/A |
| fs_call_scalar1 | 0.35% | 861,894,865 | N/A | N/A |
| IsLessThan | 0.34% | 848,813,080 | N/A | N/A |
| fs_read_named_property_miss | 0.34% | 839,182,035 | N/A | N/A |
| fs_bit_and | 0.31% | 768,909,980 | N/A | N/A |
| fs_call_scalar0 | 0.30% | 735,232,827 | N/A | N/A |
| ToPrimitive | 0.29% | 713,032,142 | N/A | N/A |
| is_null_or_undefined | 0.27% | 669,571,794 | N/A | N/A |
| fs_call_scalar3 | 0.22% | 544,805,818 | N/A | N/A |
| fs_bit_shr | 0.20% | 497,295,069 | N/A | N/A |
| sub | 0.20% | 489,600,076 | N/A | N/A |
| fs_set_number_key | 0.18% | 433,837,282 | N/A | N/A |
| fs_pair_mul_rr_split | 0.17% | 420,082,333 | N/A | N/A |
| ToNumber | 0.16% | 401,900,438 | N/A | N/A |
| fs_property_transition_flags | 0.16% | 399,369,950 | N/A | N/A |
| ToNumeric | 0.16% | 399,148,508 | N/A | N/A |
| fs_pair_add_se_split | 0.16% | 393,730,065 | N/A | N/A |
| fs_pair_add_sn_split | 0.16% | 388,146,749 | N/A | N/A |
| less_than | 0.16% | 385,682,381 | N/A | N/A |
| fs_bitwise | 0.15% | 365,113,692 | N/A | N/A |
| fs_compact_store | 0.14% | 353,637,341 | N/A | N/A |

## Fixed-work matrix (exact whole-process instructions)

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
