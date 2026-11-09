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

## Current top 50 (signed pool index)

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_typedarray_get_f64_fast | 7.49% | 18,659,113,968 | N/A | N/A |
| fs_get_numeric_index | 5.25% | 13,067,280,948 | N/A | N/A |
| get_variable | 4.82% | 12,014,298,391 | N/A | N/A |
| fs_bit_or | 4.30% | 10,698,535,183 | N/A | N/A |
| fs_element_split_index | 4.02% | 10,014,600,165 | N/A | N/A |
| fs_typedarray_set_f64_fast | 2.85% | 7,089,236,977 | N/A | N/A |
| get_property_or_array_value | 2.63% | 6,541,042,492 | N/A | N/A |
| fs_read_named_property_at | 2.54% | 6,337,276,326 | N/A | N/A |
| fs_box_number | 2.51% | 6,259,850,030 | N/A | N/A |
| cast_ref_to_i32_bool | 2.38% | 5,917,719,503 | N/A | N/A |
| fs_set_numeric_index | 2.06% | 5,127,852,353 | N/A | N/A |
| fs_call_scalar_split | 1.79% | 4,469,371,763 | N/A | N/A |
| fs_set_numeric_number | 1.44% | 3,580,731,472 | N/A | N/A |
| add | 1.20% | 3,000,556,853 | N/A | N/A |
| fs_pair_add_ns_split | 0.96% | 2,388,500,934 | N/A | N/A |
| set_property_value_at | 0.88% | 2,185,389,011 | N/A | N/A |
| fs_lazy_value | 0.67% | 1,679,104,922 | N/A | N/A |
| is_null_or_undefined | 0.65% | 1,609,749,626 | N/A | N/A |
| fs_bit_ushr | 0.60% | 1,498,553,374 | N/A | N/A |
| fs_read_method_at | 0.59% | 1,481,095,315 | N/A | N/A |
| fs_pair_add_rn_split | 0.58% | 1,453,874,747 | N/A | N/A |
| fs_pair_add_ln_split | 0.48% | 1,207,372,160 | N/A | N/A |
| fs_property_split_at | 0.48% | 1,198,685,183 | N/A | N/A |
| fs_string_write | 0.45% | 1,125,929,807 | N/A | N/A |
| set_property_value_miss | 0.44% | 1,091,815,621 | N/A | N/A |
| fs_call_scalar0 | 0.41% | 1,020,039,581 | N/A | N/A |
| fs_bit_shl | 0.40% | 987,839,085 | N/A | N/A |
| fs_is_uint8array | 0.39% | 979,773,891 | N/A | N/A |
| fs_pair_local_box | 0.39% | 966,324,742 | N/A | N/A |
| set_property_or_array_value | 0.37% | 916,489,682 | N/A | N/A |
| loose_equal | 0.36% | 889,337,527 | N/A | N/A |
| fs_read_named_property_miss | 0.35% | 870,806,939 | N/A | N/A |
| IsLessThan | 0.35% | 867,891,957 | N/A | N/A |
| fs_pair_add_rr_split | 0.31% | 774,402,951 | N/A | N/A |
| fs_call_scalar1 | 0.30% | 744,295,982 | N/A | N/A |
| fs_set_number_key | 0.26% | 654,303,117 | N/A | N/A |
| fs_bitwise | 0.25% | 628,377,844 | N/A | N/A |
| fs_bit_and | 0.25% | 626,300,791 | N/A | N/A |
| ToPrimitive | 0.24% | 601,054,947 | N/A | N/A |
| fs_lazy_box | 0.21% | 512,232,790 | N/A | N/A |
| strict_equal | 0.20% | 494,475,577 | N/A | N/A |
| fs_call_scalar3 | 0.20% | 493,351,542 | N/A | N/A |
| ToNumber | 0.19% | 473,192,476 | N/A | N/A |
| ToNumeric | 0.19% | 464,665,560 | N/A | N/A |
| fs_pair_add_nr_split | 0.16% | 390,087,995 | N/A | N/A |
| fs_bit_shr | 0.15% | 377,455,082 | N/A | N/A |
| is_primitive | 0.15% | 367,733,350 | N/A | N/A |
| sub | 0.15% | 365,200,308 | N/A | N/A |
| fs_compact_append | 0.14% | 340,683,440 | N/A | N/A |
| fs_regex_write_units | 0.14% | 340,184,854 | N/A | N/A |

## Fixed-work matrix (exact whole-process instructions)

| Workload | Before G | Signed G | Change | Main 9ac G |
| --- | ---: | ---: | ---: | ---: |
| box2d | 1.9668 | 1.9525 | -0.73% | 2.0382 |
| code-load | 5.6464 | 5.6569 | +0.19% | 5.4682 |
| crypto | 1.1648 | 1.1469 | -1.54% | 1.2425 |
| deltablue | 1.4823 | 1.4782 | -0.28% | 1.4908 |
| earley-boyer | 1.1689 | 1.1683 | -0.05% | 1.1711 |
| gbemu | 9.8151 | 9.7523 | -0.64% | 10.1140 |
| mandreel | 63.4552 | 62.6351 | -1.29% | 66.9875 |
| navier-stokes | 2.1416 | 2.1251 | -0.77% | 2.2450 |
| pdfjs | 3.9915 | 3.9722 | -0.48% | 3.8936 |
| raytrace | 1.5374 | 1.5301 | -0.47% | 1.5762 |
| regexp | 4.4687 | 4.4616 | -0.16% | 4.4444 |
| richards | 1.2228 | 1.2185 | -0.35% | 1.2903 |
| splay | 4.3878 | 4.3812 | -0.15% | 4.2929 |
| typescript | 17.7584 | 17.7240 | -0.19% | 17.6907 |
| zlib | 159.4909 | 157.9118 | -0.99% | 195.4364 |
| plb-binarytrees | 0.2281 | 0.2265 | -0.72% | 0.2486 |
| plb-nbody | 0.4516 | 0.4462 | -1.21% | 0.5071 |
| plb-spectral-norm | 0.3911 | 0.3863 | -1.23% | 0.7600 |
| page | 0.4390 | 0.4446 | +1.29% | 0.2702 |
| startup | 0.0269 | 0.0269 | +0.02% | 0.0372 |

Main deltas include already-integrated changes; only Before -> Signed isolates this
lane. The aggregate is 281.235 -> 278.645G (-0.92%); guest samples fall 1.08%.
Repeated warm page counts put the apparent first-run increase at +0.13% (five runs).
Startup is unchanged within 0.02%. Cold page/memory and release scores remain to run.

## Running changes and correctness

| Change | Measurement | Status |
| --- | --- | --- |
| Parallel profiling loop | 20 workloads; dedicated cold build 3m52s, helper rebuild 1m02s | committed |
| Signed pool index | helper 420 -> 373 native bytes; runtime text 8,638,464 -> 8,589,312 (-0.57%) | validated |

The pool uses signed saturation and an unsigned index <256 check. Negative indices,
fractions, non-finite values and negative zero keep the existing fallback. Number
fields are immutable. No new allocations, copies, tables, retained roots or cache
entries are added; allocation traffic and pool size are unchanged. Signed conversion
removes the x86 unsigned 2^31 conversion path; the unchanged raw Wasm size is 1,574,774.

Four focused default/unoptimized whole-module regressions pass. The encode-checked
threshold-2 CLI fixture and independently linked threshold-inf corpus pass. An initial
libtest filter placed before `--` accidentally selected all ignored Rust probes: nine
failed for missing external inputs; the intended threshold-2 corpus passed 4 cases.
The corrected focused encode-checked Rust corpus run is pending. No Test262 runner
was invoked. Raw logs and before/after disassembly are under target/runtime-loop-work/.

Typed-array/direct calls, hinted property reads, compile/eval and native TypeScript
remain with their owning lanes. Boxing, variable lookup and generic bitwise operations
remain sizeable costs. Peak RSS/private-memory improvement is not yet established.
