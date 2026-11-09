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

## Current top 50 (zero OR operand)

| Runtime helper | Guest share | Estimated instructions | Calls | Instructions/call |
| --- | ---: | ---: | ---: | ---: |
| fs_typedarray_get_f64_fast | 7.38% | 18,286,656,861 | N/A | N/A |
| fs_element_split_index | 5.21% | 12,918,561,992 | N/A | N/A |
| fs_get_numeric_index | 5.03% | 12,473,716,733 | N/A | N/A |
| get_variable | 4.28% | 10,599,664,132 | N/A | N/A |
| fs_typedarray_set_f64_fast | 3.77% | 9,334,817,222 | N/A | N/A |
| fs_bit_or | 3.64% | 9,018,052,380 | N/A | N/A |
| get_property_or_array_value | 3.55% | 8,799,036,990 | N/A | N/A |
| fs_box_number | 3.04% | 7,532,532,883 | N/A | N/A |
| fs_read_named_property_at | 2.49% | 6,180,309,167 | N/A | N/A |
| fs_set_numeric_index | 2.17% | 5,368,793,989 | N/A | N/A |
| cast_ref_to_i32_bool | 2.12% | 5,244,155,156 | N/A | N/A |
| fs_set_numeric_number | 2.00% | 4,954,606,536 | N/A | N/A |
| fs_call_scalar_split | 1.66% | 4,111,825,697 | N/A | N/A |
| add | 1.54% | 3,811,865,336 | N/A | N/A |
| fs_pair_add_rn_split | 1.14% | 2,827,666,249 | N/A | N/A |
| fs_lazy_value | 1.01% | 2,493,637,075 | N/A | N/A |
| set_property_value_at | 0.92% | 2,291,152,796 | N/A | N/A |
| set_property_or_array_value | 0.61% | 1,520,022,738 | N/A | N/A |
| fs_bit_ushr | 0.61% | 1,516,492,079 | N/A | N/A |
| fs_bit_shl | 0.61% | 1,510,146,141 | N/A | N/A |
| fs_read_method_at | 0.58% | 1,428,800,148 | N/A | N/A |
| fs_string_write | 0.58% | 1,428,063,115 | N/A | N/A |
| fs_pair_add_ns_split | 0.57% | 1,409,662,103 | N/A | N/A |
| IsLessThan | 0.52% | 1,290,848,229 | N/A | N/A |
| fs_property_split_at | 0.49% | 1,210,642,378 | N/A | N/A |
| fs_is_uint8array | 0.49% | 1,203,736,869 | N/A | N/A |
| set_property_value_miss | 0.46% | 1,143,654,086 | N/A | N/A |
| fs_pair_add_ln_split | 0.43% | 1,058,701,113 | N/A | N/A |
| fs_pair_add_lr_split | 0.37% | 913,215,109 | N/A | N/A |
| loose_equal | 0.36% | 904,754,345 | N/A | N/A |
| fs_pair_local_box | 0.35% | 856,167,672 | N/A | N/A |
| ToPrimitive | 0.34% | 844,329,442 | N/A | N/A |
| fs_bit_and | 0.33% | 830,383,412 | N/A | N/A |
| is_null_or_undefined | 0.33% | 811,618,497 | N/A | N/A |
| fs_pair_add_rr_split | 0.32% | 798,173,968 | N/A | N/A |
| ToNumber | 0.31% | 759,985,175 | N/A | N/A |
| fs_call_scalar0 | 0.30% | 737,799,193 | N/A | N/A |
| fs_lazy_box | 0.29% | 709,365,704 | N/A | N/A |
| fs_call_scalar1 | 0.28% | 703,982,938 | N/A | N/A |
| fs_read_named_property_miss | 0.26% | 644,199,784 | N/A | N/A |
| ToNumeric | 0.24% | 592,808,575 | N/A | N/A |
| fs_bitwise | 0.22% | 542,996,053 | N/A | N/A |
| sub | 0.22% | 542,577,864 | N/A | N/A |
| fs_call_scalar3 | 0.21% | 523,708,964 | N/A | N/A |
| fs_pair_add_nr_split | 0.18% | 438,911,131 | N/A | N/A |
| fs_call_scalar | 0.17% | 428,468,619 | N/A | N/A |
| fs_read_own_entry_at | 0.17% | 425,420,888 | N/A | N/A |
| fs_set_number_key | 0.17% | 425,071,472 | N/A | N/A |
| is_primitive | 0.16% | 385,559,913 | N/A | N/A |
| fs_property_transition_flags | 0.15% | 362,723,688 | N/A | N/A |

## Fixed-work matrix (exact whole-process instructions)

| Workload | Before G | Current G | Change | Main 9ac G |
| --- | ---: | ---: | ---: | ---: |
| box2d | 1.9668 | 1.9525 | -0.72% | 2.0382 |
| code-load | 5.6464 | 5.6467 | +0.00% | 5.4682 |
| crypto | 1.1648 | 1.1471 | -1.52% | 1.2425 |
| deltablue | 1.4823 | 1.4782 | -0.28% | 1.4908 |
| earley-boyer | 1.1689 | 1.1583 | -0.91% | 1.1711 |
| gbemu | 9.8151 | 9.7475 | -0.69% | 10.1140 |
| mandreel | 63.4552 | 61.7550 | -2.68% | 66.9875 |
| navier-stokes | 2.1416 | 2.1251 | -0.77% | 2.2450 |
| pdfjs | 3.9915 | 3.9650 | -0.67% | 3.8936 |
| raytrace | 1.5374 | 1.5301 | -0.47% | 1.5762 |
| regexp | 4.4687 | 4.4616 | -0.16% | 4.4444 |
| richards | 1.2228 | 1.2192 | -0.29% | 1.2903 |
| splay | 4.3878 | 4.3812 | -0.15% | 4.2929 |
| typescript | 17.7584 | 17.7143 | -0.25% | 17.6907 |
| zlib | 159.4909 | 157.7222 | -1.11% | 195.4364 |
| plb-binarytrees | 0.2281 | 0.2265 | -0.72% | 0.2486 |
| plb-nbody | 0.4516 | 0.4459 | -1.28% | 0.5071 |
| plb-spectral-norm | 0.3911 | 0.3863 | -1.23% | 0.7600 |
| page | 0.4390 | 0.4386 | -0.07% | 0.2702 |
| startup | 0.0269 | 0.0269 | -0.02% | 0.0372 |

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
| Zero RHS in bitwise OR | process -0.13%; zlib -0.23%; text pages unchanged, Wasm +32 bytes | validated |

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
that prototype was discarded. OR-zero only skips a pure RHS conversion.

Typed-array/direct calls, hinted property reads, compile/eval and native TypeScript
remain with their owning lanes. Boxing, variable lookup and generic bitwise operations
remain sizeable costs. Peak RSS/private-memory improvement is not yet established.
