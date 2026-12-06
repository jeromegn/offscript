# Native TypeScript compilation

Code: `47bbd61a` (compact compiler view), `18f1883c` (baseline entry bytes).
Closed native units no longer regenerate, fingerprint and fork the general
JavaScript compiler runtime. Five primitive types, checked constructor bodies,
canonical name lookups and the portable exception boundary suffice. Primitive
pooling, cleanup and normal linking remain. Escaping records and old manifests
without an entry recipe keep the general path. Native rejection is unchanged.

The small view lives for one compile and avoids initializing the process-wide
portable compiler baseline. No new cache or retention roots were added. Shared
immutable names remain lazy; source/runtime disk caches stay build-bound and
limited to 512 MiB. Small-number/ASCII metadata is still built by the passes.

## Build verification and correctness

These figures supersede the initial agent-profile measurements. Package-level
environment overrides were ignored there (root opt3, dependencies opt2, JAWSM
opt0, debug checks on). The corrected builds use `agent-cargo.sh` with Cargo
config: test262 inherits release; opt-level 3; thin LTO; 16 codegen units;
wildcard and JAWSM package opt-level 3. Cargo artifact records verify opt3 with
debug/overflow checks off for the application, JAWSM, Wasmtime, Cranelift and
TypeScript checker/compiler. The wrapper keeps its standard incremental mode.
No wrapper, target-directory variable, gate or Cargo.toml was changed.

Before is the integrated baseline `26147df8`; the shared main probe
`offscript-main-8b7618cf` rejects binarytrees (unknown alias). The measured
candidate is this worktree’s `target/release/offscript`; both binaries’ source
identities were verified against their exact compiler bytes. Full profiles,
identities and raw numbers: [native-ts-release.json](benchmarks/native-ts-release.json).

18 native regressions, three CLI/cache tests, a primitive ABI unit test and an
encode-checked threshold-2 tier0 corpus pass in the standard test profile (two
cases, 44 interpreter entries, 40 compilations); three linked-native tests pass
again after the entry follow-up. Release CLI probes pass cache replay, damage
recovery, source invalidation, link modes, mode isolation and unavailable
storage. An extra release Rust-test rerun built but remained queued for a
shared test slot and was cancelled; it is not claimed as a completed run.
Binarytrees release output matches exactly at 6, 15 and 18. Final linked Wasm
is byte-identical to baseline for input 6, all five runnable examples and the
spectral numeric probe. Generic JS is identical; Navier–Stokes rejection is
unchanged. Binary/text encoding passes. No Test262, merge, rebase or push ran.

Cached instruction counts for all runnable examples and the spectral probe
are flat (three CPU-20 samples), matching their identical generated Wasm.

## Program measurements

Wall: three alternating CPU-14 samples under both documented locks; separate
instruction samples use CPU 20, alternating RSS/fault samples CPU 21. Runtime
priming is untimed, once per binary/config. Cold clears source units; cached
retains them. The host is shared; wall results are noisy. RSS is MiB.

| Input | Stage | Wall s, before → after | Peak MiB | Faults | G instructions |
| ---: | --- | ---: | ---: | ---: | ---: |
| 15 | cold | 0.093 → 0.078 | 53.6 → 46.9 | 5,990 → 4,895 | 1.059602 → 1.013278 |
| 15 | cached | 0.090 → 0.060 | 23.2 → 23.2 | 3,231 → 3,225 | 0.883325 → 0.883326 |
| 18 | cold | 0.628 → 0.603 | 115.8 → 109.4 | 21,912 → 20,829 | 10.591894 → 10.545588 |
| 18 | cached | 0.608 → 0.626 | 85.2 → 85.6 | 19,163 → 19,158 | 10.415615 → 10.415613 |

Cold saves about 46.3M instructions: subtracting cached processes, preparation
overhead falls about 26%. Cached instructions are flat. Latest paired cold RSS
falls 6–7 MiB; cached RSS is flat within 0.4 MiB. Earlier cohorts varied, so
instruction/fault reductions are stronger evidence than small RSS differences.

Separate instrumented phase medians (three samples; not additive to wall):

| Input | Stage | Check + IR ms | Prepare total ms | Wasmtime ms | Execution ms |
| ---: | --- | ---: | ---: | ---: | ---: |
| 15 | cold | 9.7 | 14.3 | 4.3 | 44.3 |
| 15 | cached | 0.0 | 0.0 | 0.0 | 44.0 |
| 18 | cold | 10.0 | 15.0 | 4.3 | 535.0 |
| 18 | cached | 0.0 | 0.0 | 0.0 | 525.6 |

Input-6 unit stays 3,702 Wasm bytes: five program functions / 446 body bytes,
five helper/entry functions / 320 bytes. Serialized code and padded native
`.text` sizes are equal. Host binary size falls about 0.1%. This changes
preparation rather than generated runtime code; no steady-state win is claimed.

## One-time runtime compile

Full `precompile --config cli --target native` is an install/build cost, never
included in the cold program rows. A paired study on locked CPUs 14 and 15:

| Workers / cores | Wall s | CPU s | Peak MiB | Faults | G instructions |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 6.346 | 5.831 | 237.4 | 66,495 | 50.566 |
| 2 | 3.128 | 5.118 | 249.8 | 82,490 | 50.571 |

Two workers roughly halve measured median wall, with about 12 MiB extra peak
compile RSS and more faults. Instructions differ under 0.01%. CPU/wall rises
from 0.92 to 1.64, demonstrating use of both cores. This is a producer environment
choice; engine defaults and chunking policy remain unchanged. Host load varied.

Separate library Module::new compile diagnostics (three samples, ready CLI
engine; excludes serialization; library link/entry errors after compile expected):

| Artifact | Wasm bytes | Compile ms |
| --- | ---: | ---: |
| script runtime | 1,562,908 | 3474.9 |
| regex | 350,163 | 218.6 |
| normalizer | 122,850 | 31.4 |
| Temporal | 295,384 | 288.6 |
| Intl | 345,961 | 363.0 |

The script runtime has 4,034 functions / 928,115 body bytes versus five program
functions / 446 bytes. Compiler-symbol self samples put regalloc near 29%,
safepoints 3% and machine lowering 4%. These exclude common allocators, inlined
and unknown code; they are not inclusive pass timings. Function parallelism
already existed. Earlier optimizer/regalloc experiments raised cached
instructions and remain rejected. All functions in these numeric workloads
are used, so lazy compilation cannot remove their measured 4–5 ms compile.

## Reference comparison

PLB, verified release CLI, three output-checked samples on locked CPU 14; ready
runtime and cold source units. Instructions are separate CPU-20 samples.
Host load was high; cross-engine wall comparisons need caution. RSS is MiB.

| Engine | Input | Wall s | Peak MiB | Faults | G instructions |
| --- | ---: | ---: | ---: | ---: | ---: |
| offscript-native | 15 | 0.082 | 54.2 | 4,811 | 1.013 |
| offscript-ts-hints | 15 | 0.569 | 78.8 | 9,123 | 9.841 |
| offscript-js | 15 | 0.530 | 79.6 | 10,588 | 10.264 |
| quickjs-ng | 15 | 1.027 | 31.3 | 7,561 | 13.719 |
| deno | 15 | 0.143 | 90.3 | 11,536 | 1.518 |
| offscript-native | 18 | 0.642 | 115.4 | 20,749 | 10.546 |
| offscript-ts-hints | 18 | 5.640 | 259.3 | 56,092 | 105.148 |
| offscript-js | 18 | 5.596 | 269.8 | 59,384 | 110.178 |
| quickjs-ng | 18 | 14.211 | 259.3 | 65,931 | 145.169 |
| deno | 18 | 0.995 | 533.4 | 125,363 | 11.255 |

Ready-runtime input 15 is below 100 ms total; input 18 is dominated by execution.
Cold input-15 RSS still exceeds QuickJS. Next targets are TypeScript checking
and primitive metadata builders. A native-only runtime package could reduce
the dominant install cost, but needs an ABI/built-in correctness study. Native
rejection, generic defaults and cache bounds are unchanged. Nothing was pushed.
