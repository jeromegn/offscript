# Runtime tooling performance

Retargeted by the 07:24 integrator note: Uglify first, then Prettier/Terser toward V8 jitless. The numeric batch is committed and measured; no new numeric-family items remain in this lane.

## Baseline and protocol

Own release build, three counted repetitions, CPUs 23–25. Runtime and units primed untimed; setup-subtracted instructions/iteration are primary. All three engines agree on each digest. Wall/cycles below the quiet-core rule are not used for decisions.

| Workload | Ferro G/it | QuickJS-NG G/it | V8 jitless G/it | F/Q | F/V8 |
| --- | ---: | ---: | ---: | ---: | ---: |
| tooling-uglify | 6.698582 | 8.672095 | 3.927317 | 0.772 | 1.706 |
| tooling-prettier | 7.650881 | 7.170798 | 2.997528 | 1.067 | 2.552 |
| tooling-terser | 5.165960 | 5.230443 | 2.351467 | 0.988 | 2.197 |

The retarget note says Uglify is 1.80x QuickJS. Its actual recorded scoreboard is 6.7595G vs 8.6670G (0.780x); this own-build baseline also beats QuickJS. Do not claim this discrepancy as a new optimization. Prettier/Terser remain about 2.55x/2.20x V8 jitless.

## Profile first

instructions:u profiles at 997 Hz, three fixed iterations, CPUs 20–22. Runtime and full unit primed untimed, private perf maps stay under target/. Profiles include library initialization; Uglify’s dynamic Function initialization still contributes host compiler work. The scoreboard subtracts the zero-iteration setup. Initial concurrent default perf buffers failed; bounded eight-page buffers pass.

| Rank | Uglify | Prettier | Terser |
| --- | --- | --- | --- |
| 1 | fs_instance_of_object (8.07%) | strict_equal (7.09%) | fs_instance_of_object (10.43%) |
| 2 | fs_read_method_at (3.37%) | fs_get_property_value_walk (6.67%) | fs_call_scalar_explicit (5.24%) |
| 3 | cast_ref_to_i32_bool (2.87%) | fs_call_scalar_explicit (3.73%) | get_variable (4.87%) |
| 4 | instance_of (2.81%) | fs_scalar_fallback (3.69%) | fs_scope_read (4.50%) |
| 5 | fs_call_scalar_explicit (2.65%) | get_variable_slow (3.38%) | instance_of (4.04%) |
| 6 | fs_set_named_after_own_miss (1.30%) | fs_call_scalar1 (3.31%) | fs_call_scalar1 (3.51%) |
| 7 | fs_call_scalar1 (1.09%) | variablemap_get (2.85%) | get_variable_slow (3.13%) |
| 8 | fs_intrinsic_pop_0 (1.07%) | get_variable (2.77%) | fs_read_method_at (2.94%) |
| 9 | fs_compact_store (1.05%) | fs_read_named_property_miss (2.54%) | fs_scalar_fallback (2.89%) |
| 10 | fs_call_scalar3 (1.04%) | fs_scalar_body_Array_isArray (2.05%) | variablemap_get (2.56%) |

Uglify/Terser: `fs_instance_of_object` plus `instance_of` are the first runtime target. Its constructor PropertyMap is already guarded before it calls `fs_inherits_function_has_instance`, which reloads/rechecks that same map. Investigate reusing that stable proof without caching or skipping observable @@hasInstance/prototype behavior.
Prettier: strict_equal and property walks lead; coordinate shared property/call work through this doc. No changes in those helpers yet.
zoo-perf coordination: Uglify’s setup is ~9.56G instructions and ~193 dynamic Function constructors. Keep compiler/eval work in that lane; the steady-state target here is runtime helpers.

## Fast loop

Use scripts/runtime-loop.sh --bench-workloads tooling-uglify,tooling-prettier,tooling-terser --label LABEL --reps 2. This retains the legacy default for other lanes.
The selected matrix has 13 scripts: three fixed workloads plus three zero-iteration controls, six Zoo gate kernels and startup. Setup/check and async completion are preserved; timing/JSON output is replaced by deterministic digest output for entry-counter comparison.
Target kernel rows subtract setup instructions and divide by each manifest’s iteration count. Receipt identity includes the selected input bytes, so target sets do not overwrite the legacy main receipt; changed inputs suppress previous deltas.
Source-edit build checks and baseline SHA receipts remain enabled. Existing runtime-loop/release guest Wasm/native equivalence is verified for the numeric matrix (20 units / 38 native sections); no host-profile process-count comparisons are mixed.
Scratch: target/tooling-baseline/sb.json, *-profile.md and per-target/profile/symbols.json; target/runtime-loop-work/tooling-base/.

## Retained numeric batch

ef93eaa3: zero-mask magnitude tests (-0.0506% isolated matrix). 5c9f64fb: direct nullable/immediate truthiness (-0.1985%). c39588f3: unsigned Number comparison (-0.0181%). Combined 221.740368 -> 221.148198G (-0.2671%); runtime native text -28 KiB, cwasm -32 KiB, Wasm +8 B.
474 library tests pass, 22 ignored; six whole-module variants; threshold-2 corpus eight variants / 42 entries / 22 compilations; inf corpus eight variants / 2,102 entries / zero compilations. No failures or Test262 runs.
Startup effectively unchanged; no RSS win. Isolated page RSS +200 KiB, sampled private +148 KiB, faults +2 (noise). Last repeated page F/Q RSS ~64/35 MiB. Full numeric results are in commit 594c4b52’s version of this document.
Tooling commits 2bd37564 and 2a4245b1 add diagnostic truthiness bins, guard source snapshots and preserve baseline identity. No runtime roots/caches added.

## Checks and remaining work

Initial standard-harness baseline and the 13-script loop pass. Next: optimize the profiled helper, compare all three kernels and six Zoo gates, add focused semantics coverage, retain only measured wins. Handoff stays under 150 lines.
No merges, pushes, protected-file edits or Wasmtime edits. agents.py check and Python syntax checks pass.

## Numeric batch Zoo scores (three repetitions, locked CPU 14; shared host)

| Score | Ferroscript | QuickJS-NG | F/Q |
| --- | ---: | ---: | ---: |
| Richards | 1125 | 697 | 1.61 |
| DeltaBlue | 1222 | 645 | 1.89 |
| Crypto | 2453 | 1037 | 2.37 |
| RayTrace | 2687 | 1828 | 1.47 |
| EarleyBoyer | 5093 | 1577 | 3.23 |
| RegExp | 793 | 320 | 2.48 |
| Splay | 2706 | 1111 | 2.44 |
| SplayLatency | 2931 | 3449 | 0.85 |
| NavierStokes | 1773 | 805 | 2.20 |
| PdfJS | 3334 | 2571 | 1.30 |
| Mandreel | 923 | 919 | 1.00 |
| MandreelLatency | 7101 | 4655 | 1.53 |
| Gameboy | 8690 | 7674 | 1.13 |
| CodeLoad | 326 | 18499 | 0.02 |
| Box2D | 5169 | 4635 | 1.12 |
| zlib | 2535 | 2232 | 1.14 |
| Typescript | 25665 | 14075 | 1.82 |

