# Runtime performance lane

## Iteration and measurement

`scripts/runtime-loop.sh --label NAME` builds the runtime-loop profile through the
`agent-cargo.sh rustc` passthrough, holding the standard shared build slot and
memory/CPU limits. `--build-only --release` builds the release CLI. Neither changes
the protected wrapper, RUSTC_WRAPPER or CARGO_TARGET_DIR. Initial cold profile builds
compile dependencies; subsequent helper edits reuse them. Runtime/unit Wasm and
native text are byte-identical between iteration and release (checked before changes).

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

## Current top 50 (scope identity)

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_typedarray_get_f64_fast | 8.74% | 21,704,466,016 | N/A | N/A |
| fs_get_numeric_index | 5.51% | 13,687,713,783 | N/A | N/A |
| fs_element_split_index | 5.36% | 13,316,025,000 | N/A | N/A |
| get_variable | 4.63% | 11,502,892,895 | N/A | N/A |
| fs_bit_or | 4.05% | 10,058,417,087 | N/A | N/A |
| fs_box_number | 3.33% | 8,275,951,852 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.24% | 8,036,653,862 | N/A | N/A |
| get_property_or_array_value | 2.99% | 7,415,110,042 | N/A | N/A |
| fs_read_named_property_at | 2.64% | 6,547,519,364 | N/A | N/A |
| fs_set_numeric_index | 2.23% | 5,540,187,244 | N/A | N/A |
| fs_call_scalar_split | 1.93% | 4,786,153,663 | N/A | N/A |
| cast_ref_to_i32_bool | 1.85% | 4,589,509,863 | N/A | N/A |
| fs_set_numeric_number | 1.65% | 4,094,864,480 | N/A | N/A |
| add | 1.47% | 3,649,812,238 | N/A | N/A |
| set_property_value_at | 1.07% | 2,648,781,149 | N/A | N/A |
| fs_lazy_value | 0.84% | 2,086,041,433 | N/A | N/A |
| fs_pair_add_rn_split | 0.76% | 1,881,598,987 | N/A | N/A |
| fs_bit_shl | 0.71% | 1,763,033,452 | N/A | N/A |
| fs_bit_ushr | 0.65% | 1,606,058,257 | N/A | N/A |
| fs_read_method_at | 0.58% | 1,448,058,563 | N/A | N/A |
| fs_is_uint8array | 0.50% | 1,245,323,751 | N/A | N/A |
| fs_property_split_at | 0.48% | 1,201,571,373 | N/A | N/A |
| loose_equal | 0.44% | 1,103,336,869 | N/A | N/A |
| IsLessThan | 0.41% | 1,025,540,874 | N/A | N/A |
| set_property_or_array_value | 0.41% | 1,020,348,689 | N/A | N/A |
| fs_pair_add_rr_split | 0.40% | 995,974,571 | N/A | N/A |
| fs_bit_and | 0.39% | 970,856,952 | N/A | N/A |
| set_property_value_miss | 0.39% | 970,816,520 | N/A | N/A |
| fs_pair_add_ln_split | 0.39% | 957,704,786 | N/A | N/A |
| fs_string_write | 0.38% | 947,250,667 | N/A | N/A |
| fs_pair_add_ns_split | 0.38% | 931,954,034 | N/A | N/A |
| is_null_or_undefined | 0.30% | 750,444,238 | N/A | N/A |
| fs_call_scalar0 | 0.29% | 731,840,857 | N/A | N/A |
| fs_call_scalar1 | 0.28% | 683,782,433 | N/A | N/A |
| fs_pair_local_box | 0.26% | 637,178,178 | N/A | N/A |
| ToPrimitive | 0.24% | 605,277,162 | N/A | N/A |
| fs_read_named_property_miss | 0.24% | 603,554,698 | N/A | N/A |
| fs_lazy_box | 0.22% | 554,468,623 | N/A | N/A |
| fs_call_scalar3 | 0.21% | 514,420,129 | N/A | N/A |
| fs_pair_add_nr_split | 0.20% | 495,984,765 | N/A | N/A |
| fs_string_concat | 0.19% | 461,653,948 | N/A | N/A |
| fs_call_scalar2 | 0.18% | 449,512,325 | N/A | N/A |
| fs_compact_append | 0.17% | 415,814,318 | N/A | N/A |
| ToNumeric | 0.17% | 409,983,605 | N/A | N/A |
| strict_equal | 0.17% | 409,743,022 | N/A | N/A |
| fs_set_number_key | 0.15% | 376,167,476 | N/A | N/A |
| fs_get_property_value_walk | 0.15% | 375,996,288 | N/A | N/A |
| sub | 0.15% | 375,257,029 | N/A | N/A |
| fs_bitwise | 0.15% | 368,002,379 | N/A | N/A |
| is_primitive | 0.15% | 360,553,017 | N/A | N/A |

## Fixed-work matrix (exact whole-process instructions)

| Workload | Before G | Current G | Change | Main 9ac G |
| --- | ---: | ---: | ---: | ---: |
| box2d | 1.9668 | 1.9525 | -0.73% | 2.0382 |
| code-load | 5.6464 | 5.6468 | +0.01% | 5.4682 |
| crypto | 1.1648 | 1.1469 | -1.54% | 1.2425 |
| deltablue | 1.4823 | 1.4782 | -0.28% | 1.4908 |
| earley-boyer | 1.1689 | 1.1583 | -0.91% | 1.1711 |
| gbemu | 9.8151 | 9.7487 | -0.68% | 10.1140 |
| mandreel | 63.4552 | 61.7577 | -2.68% | 66.9875 |
| navier-stokes | 2.1416 | 2.1251 | -0.77% | 2.2450 |
| pdfjs | 3.9915 | 3.9645 | -0.68% | 3.8936 |
| raytrace | 1.5374 | 1.5301 | -0.47% | 1.5762 |
| regexp | 4.4687 | 4.4616 | -0.16% | 4.4444 |
| richards | 1.2228 | 1.2185 | -0.35% | 1.2903 |
| splay | 4.3878 | 4.3812 | -0.15% | 4.2929 |
| typescript | 17.7584 | 17.7126 | -0.26% | 17.6907 |
| zlib | 159.4909 | 158.0845 | -0.88% | 195.4364 |
| plb-binarytrees | 0.2281 | 0.2265 | -0.72% | 0.2486 |
| plb-nbody | 0.4516 | 0.4459 | -1.28% | 0.5071 |
| plb-spectral-norm | 0.3911 | 0.3863 | -1.24% | 0.7600 |
| page | 0.4390 | 0.4387 | -0.07% | 0.2702 |
| startup | 0.0269 | 0.0269 | +0.01% | 0.0372 |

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
| Scope identity first | process -0.27% further; Mandreel -1.40%; helper 389 -> 361 bytes | validated |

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
regressions pass across both compiler variants. Repeated instruction counts and
its encode-checked tier0 selection are pending. No state or allocation was added.

Typed-array/direct calls, hinted property reads, compile/eval and native TypeScript
remain with their owning lanes. Boxing, variable lookup and generic bitwise operations
remain sizeable costs. Peak RSS/private-memory improvement is not yet established.
