# Runtime performance lane

## Iteration and measurement

`scripts/runtime-loop.sh --label NAME` builds the runtime-loop profile through the
`agent-cargo.sh rustc` passthrough, holding the standard shared build slot and
memory/CPU limits. `--build-only --release` builds the release CLI. Neither changes
the protected wrapper, RUSTC_WRAPPER or CARGO_TARGET_DIR. Initial cold profile builds
compile dependencies; subsequent helper edits reuse them. Runtime/unit Wasm and
native text equivalence with release still needs its first check.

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

## Current top 50 (before helper changes)

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_typedarray_get_f64_fast | 7.58% | 19,064,355,360 | N/A | N/A |
| fs_get_numeric_index | 5.37% | 13,520,943,343 | N/A | N/A |
| get_variable | 5.32% | 13,396,439,089 | N/A | N/A |
| fs_bit_or | 4.73% | 11,909,808,630 | N/A | N/A |
| fs_element_split_index | 4.16% | 10,463,775,116 | N/A | N/A |
| get_property_or_array_value | 2.79% | 7,009,751,913 | N/A | N/A |
| fs_typedarray_set_f64_fast | 2.73% | 6,860,475,806 | N/A | N/A |
| fs_box_number | 2.63% | 6,614,977,089 | N/A | N/A |
| fs_read_named_property_at | 2.59% | 6,506,475,500 | N/A | N/A |
| fs_call_scalar_split | 2.25% | 5,651,339,043 | N/A | N/A |
| cast_ref_to_i32_bool | 2.23% | 5,616,865,464 | N/A | N/A |
| fs_set_numeric_index | 2.00% | 5,025,990,645 | N/A | N/A |
| fs_set_numeric_number | 1.51% | 3,799,646,115 | N/A | N/A |
| add | 1.17% | 2,943,532,980 | N/A | N/A |
| fs_pair_add_ns_split | 1.11% | 2,789,232,159 | N/A | N/A |
| set_property_value_at | 0.82% | 2,067,251,429 | N/A | N/A |
| fs_lazy_value | 0.82% | 2,057,902,421 | N/A | N/A |
| fs_pair_add_rn_split | 0.78% | 1,974,673,499 | N/A | N/A |
| fs_read_method_at | 0.69% | 1,728,255,677 | N/A | N/A |
| fs_property_split_at | 0.65% | 1,639,132,929 | N/A | N/A |
| fs_string_write | 0.59% | 1,486,979,523 | N/A | N/A |
| fs_pair_add_ln_split | 0.56% | 1,400,185,063 | N/A | N/A |
| fs_bit_ushr | 0.51% | 1,280,652,819 | N/A | N/A |
| fs_bit_shl | 0.43% | 1,075,111,177 | N/A | N/A |
| set_property_value_miss | 0.42% | 1,065,393,261 | N/A | N/A |
| fs_pair_local_box | 0.41% | 1,037,488,656 | N/A | N/A |
| is_null_or_undefined | 0.38% | 961,191,158 | N/A | N/A |
| fs_pair_add_rr_split | 0.38% | 960,572,556 | N/A | N/A |
| set_property_or_array_value | 0.35% | 875,456,981 | N/A | N/A |
| loose_equal | 0.34% | 866,577,271 | N/A | N/A |
| fs_call_scalar0 | 0.34% | 860,870,888 | N/A | N/A |
| IsLessThan | 0.34% | 849,061,544 | N/A | N/A |
| fs_bit_and | 0.28% | 696,511,988 | N/A | N/A |
| fs_is_uint8array | 0.27% | 681,006,695 | N/A | N/A |
| fs_lazy_box | 0.26% | 654,872,573 | N/A | N/A |
| fs_bit_shr | 0.25% | 626,210,493 | N/A | N/A |
| fs_read_named_property_miss | 0.25% | 621,388,907 | N/A | N/A |
| fs_call_scalar3 | 0.25% | 620,040,006 | N/A | N/A |
| fs_set_number_key | 0.23% | 581,835,203 | N/A | N/A |
| fs_call_scalar1 | 0.22% | 554,896,096 | N/A | N/A |
| is_primitive | 0.22% | 550,452,103 | N/A | N/A |
| ToNumber | 0.22% | 541,759,886 | N/A | N/A |
| ToNumeric | 0.21% | 534,766,017 | N/A | N/A |
| ToPrimitive | 0.20% | 511,141,046 | N/A | N/A |
| fs_pair_add_sn_split | 0.20% | 495,491,817 | N/A | N/A |
| propertymap_get | 0.17% | 424,507,253 | N/A | N/A |
| fs_bitwise | 0.16% | 406,354,148 | N/A | N/A |
| sub | 0.15% | 374,595,521 | N/A | N/A |
| strict_equal | 0.14% | 359,420,563 | N/A | N/A |
| fs_pair_add_se_split | 0.14% | 357,977,141 | N/A | N/A |

## Matrix before helper changes

| Workload | Exact process G | Main 9ac4339f G | Change | Faults |
| --- | ---: | ---: | ---: | ---: |
| box2d | 2.0029 | 2.0382 | -1.73% | 2,139 |
| code-load | 5.9431 | 5.4682 | +8.69% | 17,446 |
| crypto | 1.1676 | 1.2425 | -6.03% | 1,512 |
| deltablue | 1.4871 | 1.4908 | -0.25% | 1,594 |
| earley-boyer | 1.2665 | 1.1711 | +8.15% | 4,472 |
| gbemu | 9.9119 | 10.1140 | -2.00% | 5,939 |
| mandreel | 63.5781 | 66.9875 | -5.09% | 10,679 |
| navier-stokes | 2.1459 | 2.2450 | -4.41% | 1,862 |
| pdfjs | 4.1088 | 3.8936 | +5.53% | 5,274 |
| raytrace | 1.5424 | 1.5762 | -2.14% | 1,530 |
| regexp | 4.4915 | 4.4444 | +1.06% | 4,191 |
| richards | 1.2251 | 1.2903 | -5.05% | 1,466 |
| splay | 5.2837 | 4.2929 | +23.08% | 45,033 |
| typescript | 18.6423 | 17.6907 | +5.38% | 23,110 |
| zlib | 160.2326 | 195.4364 | -18.01% | 60,411 |
| plb-binarytrees | 0.2331 | 0.2486 | -6.22% | 1,562 |
| plb-nbody | 0.4544 | 0.5071 | -10.39% | 1,410 |
| plb-spectral-norm | 0.3931 | 0.7600 | -48.27% | 1,479 |
| page | 0.4593 | 0.2702 | +69.95% | 7,369 |
| startup | 0.0282 | 0.0372 | -24.11% | 1,155 |

These main deltas include already-integrated changes since the frozen probe; they
are not effects of this lane. The baseline above is the session source built with
the wrapper profile inheriting runtime-loop settings; the dedicated profile is building.

## Running changes and remaining work

| Change | Measurement | Status |
| --- | --- | --- |
| Fixed-work profiling loop | 20 workloads pass; full before/main profiles saved | ready |
| Signed small-number pool index | expected fewer conversion branches; no allocation/layout change | next |

No Test262 was run. Typed-array access/direct calls, hinted property reads, compile/eval
and native TypeScript remain with their owning lanes. Top typed-array helpers are
recorded here for coordination. Boxing, variable lookup and generic bitwise operations
remain sizeable costs. No runtime resident-memory reduction is claimed by the tooling.
