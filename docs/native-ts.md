# Native TypeScript compilation

Closed native units now prepare a small primitive compiler view instead of
regenerating, fingerprinting and forking the general JavaScript runtime view.
The shared runtime is already compiled before any cold or cached benchmark.
This replaces the earlier handoff’s ambiguous runtime-included “cold” rows.

## Change and lifetime

The new view has five primitive types, constructor bodies checked against the
real runtime in a unit test, and the existing portable exception boundary.
Native IR already resolves bindings, numeric representations and control flow;
primitive pooling and the ordinary unit linker, final cleanup and exception
handling remain. Final primitive types are checked against the runtime manifest.
Escaping records and manifests without an entry recipe keep the general path.
Native rejection and generic compilation settings are unchanged.

Each source compile owns this small view. Canonical names are shared immutable
lookups; no runtime-body copies, new process cache or retention roots are added.
The existing source/runtime cache remains versioned, build-bound and limited
to 512 MiB. The primitive passes still construct temporary small-number and
ASCII pool metadata; TypeScript checking is now the main preparation cost.

## Validation

18 focused native regressions, three CLI/cache tests, the new primitive ABI
test and an encode-checked tier-0 syntax corpus at threshold 2 pass (two cases,
44 interpreter entries, 40 compilations). The added linked checks cover Unicode
concatenation, operand effects, negative zero, NaN and numeric string coercion.
Binarytrees output matches independently calculated expectations at 6, 15 and 18.
All five runnable examples agree; Navier–Stokes keeps its existing rejection.
The binary/text encoder comparison passes; a generic JS smoke has identical
Wasm before and after. Agent check and diff check pass. No Test262 was run.

## Program measurements

Before is this lane’s integrated baseline `26147df8`; the shared main probe
`ferroscript-main-8b7618cf` still rejects the source (`unknown type alias`).
The candidate is this worktree’s `target/release/ferroscript`. Its embedded
source identity was verified against the exact compiler bytes. The build uses
`agent-cargo.sh` with release-equivalent profile overrides because that wrapper
fixes `--profile test262` and cannot also accept `--release`. Identities and
numbers are in [native-ts-program.json](benchmarks/native-ts-program.json).

Three alternating samples, CPU 14 under both documented locks; instructions
are separate `perf stat -e instructions:u` samples. The host was heavily shared;
wall times are noisy. Cold clears source units with a ready runtime. Cached
also retains the source unit. RSS is actual process peak, in MiB.

| Input | Stage | Wall s, before → after | Peak MiB | Faults | G instructions |
| ---: | --- | ---: | ---: | ---: | ---: |
| 15 | cold | 0.093 → 0.085 | 58.8 → 50.6 | 6,305 → 5,071 | 1.181479 → 1.130357 |
| 15 | cached | 0.068 → 0.061 | 25.7 → 25.7 | 3,383 → 3,375 | 0.963392 → 0.963378 |
| 18 | cold | 0.636 → 0.626 | 121.1 → 113.4 | 22,280 → 21,008 | 11.700671 → 11.649491 |
| 18 | cached | 0.622 → 0.625 | 87.7 → 87.8 | 19,322 → 19,317 | 11.482521 → 11.482510 |

Source-cold runs save about 51.1M instructions and 1,250 faults. Subtracting
the cached process, preparation/startup instructions fall about 23.4%. Cached
instructions are flat at both sizes. Cold peak RSS falls 7.8–8.2 MiB in the
repeat; the first batch showed 4–7 MiB. No cached RSS win is claimed.

The nonescaping examples and spectral numeric probe save 50.9–51.3M cold
instructions and roughly 1,250 faults each. Their cached instructions are flat
(within 0.03%). `records.ts` takes the general fallback and is flat.

Separate phase medians on CPU 15 (instrumented; not additive to normal wall):

| Input | Stage | Check + IR ms | Prepare total ms | Wasmtime ms | Execution ms |
| ---: | --- | ---: | ---: | ---: | ---: |
| 15 | cold | 14.5 | 20.8 | 5.8 | 50.8 |
| 15 | cached | 0.0 | 0.0 | 0.0 | 53.3 |
| 18 | cold | 22.0 | 30.6 | 8.3 | 678.5 |
| 18 | cached | 0.0 | 0.0 | 0.0 | 684.6 |

Input-6 unit Wasm falls 3,702 → 3,537 bytes. Its five program functions remain
446 body bytes; the five helper/entry functions fall 320 → 312 body bytes.
The 1,562,908-byte shared runtime (4,034 functions, 928,115 body bytes) is
mapped, not compiled per source. Runtime code and Wasmtime defaults are unchanged.

## One-time runtime compile

`precompile --config cli --target native`, with an empty output/private cache,
costs about 69.96G instructions before and after (under 0.01% difference).
This is the complete CLI distribution, including optional engines and entry
modules, not just the script runtime. Three samples peak at about 230–233 MiB;
median wall is 9.35 s before / 7.06 s after on the noisy host. Instruction
counts show no compilation improvement; the wall difference is not a win.

Single-core runs use `RAYON_NUM_THREADS=1`; sampled compilation appears on the
guest thread. Function parallelism remains enabled; no allocator, optimizer or
generic compiler setting changed. The source compile is only about 6–8 ms;
current stack sampling is too sparse for reliable pass attribution. Prior
whole-module profiling and rejected register-allocation settings remain in
[native-ts-cold.json](benchmarks/native-ts-cold.json), with runtime compile
kept separate from cold program costs.

## Remaining costs

Ready-runtime input 15 is below 100 ms total in the repeat; the program compile
itself is well below the 300 ms target. Input 18 is dominated by execution.
Further gains should target the TypeScript check and small primitive metadata
builders. One-time package compilation still needs separate helper/engine
profiling and a multicore study. No lazy compiler or custom Cranelift mode was
added. Nothing was pushed.
