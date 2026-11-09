# Native TypeScript compilation

Code: `47bbd61a` (compact compiler view), `18f1883c` (baseline entry bytes).
A closed native source no longer regenerates, fingerprints and forks the
general JavaScript compiler runtime. Its small view has five primitive types,
checked constructor bodies, canonical name lookups and the portable exception
boundary. Primitive pooling, final cleanup and the ordinary linker remain.
Escaping records and old manifests without an entry recipe use the general path.
Rejection, class/nullable/recursive proofs and generic settings are unchanged.

The view lives for one compile. No runtime body copies, process cache or new
retention roots are added. Existing source/runtime caches remain build-bound
and limited to 512 MiB. TypeScript checking now dominates preparation; temporary
small-number and ASCII pool metadata are still built by the primitive passes.

## Correctness and code size

18 focused native tests, three CLI/cache tests, a primitive-ABI unit test and
the encode-checked tier-0 syntax corpus at threshold 2 pass (two cases, 44
interpreter entries, 40 compilations). Three linked-native tests pass again
after the entry follow-up. Coverage includes recursive classes, null errors,
cache damage/invalidation, Unicode, operand effects, NaN and negative zero.
Binarytrees matches exact expected output at 6, 15 and 18. Final linked Wasm
is byte-identical to the baseline for input 6, all five runnable examples and
the spectral numeric probe. Generic JS smoke is identical; the Navier–Stokes
rejection is unchanged. Binary/text encoding, agent check and diff check pass.
No Test262, merge, rebase, stash or push was performed.

Input-6 Wasm stays 3,702 bytes: five program functions / 446 body bytes and
five helper/entry functions / 320 bytes. Serialized native code stays 26,656
bytes with padded `.text` at 12 KiB. Host `.text` grows only 5.5 KiB (<0.02%).
The separately compiled runtime is 1,562,908 Wasm bytes: 4,034 functions and
928,115 body bytes. It is mapped, not recompiled for each source.

## Program measurements

Before is the integrated baseline `26147df8`. The shared main probe
`ferroscript-main-8b7618cf` still rejects the acceptance source (unknown alias).
The final measured CLI is this worktree’s `target/release/ferroscript`; its
embedded source identity matches the committed bytes. Build only used
`agent-cargo.sh`. These figures use root opt-level 3, dependencies 2 and
JAWSM 0, with debug/overflow checks: they are not full-release measurements. Full identities,
samples and methods: [native-ts-program.json](benchmarks/native-ts-program.json).

Wall: three alternating CPU-14 samples under both documented locks. Separate
`instructions:u` samples use CPU 20; alternating RSS/fault samples use CPU 21.
Runtime priming is untimed, once per binary/config.
Cold clears source units; cached retains them. The host is shared and wall
results are noisy. RSS is actual process peak in MiB.

| Input | Stage | Wall s, before → after | Peak MiB | Faults | G instructions |
| ---: | --- | ---: | ---: | ---: | ---: |
| 15 | cold | 0.087 → 0.083 | 58.7 → 51.3 | 6,276 → 5,065 | 1.181470 → 1.130709 |
| 15 | cached | 0.057 → 0.058 | 25.6 → 26.1 | 3,376 → 3,369 | 0.963393 → 0.963390 |
| 18 | cold | 0.623 → 0.606 | 120.7 → 114.0 | 22,311 → 20,955 | 11.700634 → 11.649860 |
| 18 | cached | 0.597 → 0.606 | 87.6 → 88.5 | 19,314 → 19,305 | 11.482517 → 11.482520 |

Cold saves about 50.8M instructions and 1,200–1,400 faults. Subtracting cached
processes, preparation/startup instructions fall about 23%. Cached instructions
are flat. Initial example/probe measurements save 50.9–51.3M cold instructions;
the final byte-identical Wasm proves those programs retain baseline code.

No reliable peak-RSS win is claimed. Cohorts vary from flat to 4–9 MiB cold
reductions; one cohort also showed ~5 MiB higher cached peaks, while another
did not. Smaps diagnostics show identical
anonymous residency (2,076 KiB in an allocation-free loop; about 73,312 KiB
during input 18), with different file-backed module residency. Peak/phase
attribution remains unresolved; fewer allocations/faults do not prove less RSS.

Separate instrumented final diagnostics (single samples, not additive to wall):

| Input | Stage | Check + IR ms | Prepare total ms | Wasmtime ms | Execution ms |
| ---: | --- | ---: | ---: | ---: | ---: |
| 15 | cold | 12.5 | 17.5 | 5.2 | 46.9 |
| 15 | cached | 0.0 | 0.0 | 0.0 | 47.5 |
| 18 | cold | 11.9 | 17.4 | 5.4 | 568.7 |
| 18 | cached | 0.0 | 0.0 | 0.0 | 594.0 |

## One-time runtime compile

Full `precompile --config cli --target native` costs about 69.96G instructions
before and after. This includes script runtime, entries and optional engines;
it is an install/build cost, never included in the cold program rows above.
A paired study on locked CPUs 14 and 15 (three samples, shared host) gives:

| Workers / cores | Wall s | Peak MiB | Faults | G instructions |
| --- | ---: | ---: | ---: | ---: |
| 1 | 6.075 | 237.2 | 62,602 | 69.950 |
| 2 | 3.779 | 259.4 | 84,772 | 69.969 |

Two workers cut wall 38%, costing 22 MiB peak and more install-time faults.
Instructions differ 0.03%. Engine defaults remain unchanged; this is a producer
environment choice. One worker dominates sampled compilation, with minor
caller-side adapter work. CPU/wall rises from 0.99 to 1.66, confirming use of
both cores. Function parallelism was already enabled.

A separate instrumented build attributes Wasmtime + serialization to script
runtime 4,701 ms; regex 280; normalizer 39; Temporal 404; Intl 497; entries and
shell about 8. Hooks were removed before handoff. Compiler-symbol self samples
put regalloc near 30% (package) / 32% (program), safepoints near 3% and machine
lowering near 4%. These exclude common allocators/unknown symbols and are not
inclusive pass timings. Prior Cranelift experiments raised cached instructions
6–45% and remain rejected. All functions in these small numeric workloads are
used, so lazy compilation cannot remove their measured 5–6 ms code compile.

## Reference comparison

PLB output-checked cohort at `47bbd61a`, three samples on locked CPU 14; ready
runtime, cold source units. Instructions are separate CPU-20 samples. Host
load was 50–80; cross-engine wall comparisons need caution. RSS is MiB.

| Engine | Input | Wall s | Peak MiB | Faults | G instructions |
| --- | ---: | ---: | ---: | ---: | ---: |
| ferro-native | 15 | 0.130 | 55.9 | 5,039 | 1.130 |
| ferro-ts-hints | 15 | 1.868 | 80.1 | 9,520 | 10.415 |
| ferro-js | 15 | 1.483 | 81.6 | 10,999 | 10.648 |
| quickjs-ng | 15 | 1.412 | 31.3 | 7,558 | 13.719 |
| deno | 15 | 0.220 | 103.3 | 11,278 | 1.331 |
| ferro-native | 18 | 0.652 | 118.3 | 20,971 | 11.650 |
| ferro-ts-hints | 18 | 5.628 | 262.4 | 56,515 | 111.058 |
| ferro-js | 18 | 5.808 | 272.4 | 59,868 | 114.322 |
| quickjs-ng | 18 | 14.604 | 259.3 | 65,933 | 145.159 |
| deno | 18 | 0.829 | 269.0 | 54,221 | 11.217 |

Native beats QuickJS instructions at both sizes. At 18 it uses 3.9% more
instructions than Deno; cold input-15 RSS still exceeds QuickJS. Final entry
preservation keeps cached instructions flat. Source-cold input 15 is now 83 ms;
input 18 is dominated by execution. Further work should target TypeScript
checking, primitive metadata builders and load-phase RSS attribution. A native
runtime package needs an ABI study; the script runtime dominates install cost.
Generic defaults and lazy/chunking policies are unchanged. Nothing was pushed.
