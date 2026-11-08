# Native TypeScript runtime metadata reuse

Branch `agent/native-ts`; code commit `c522e0eb`, after merging trunk in `0f5ae476`.
The established native subset and source/runtime caches remain. Native rejection
still requires explicit `--mode js` for broader syntax.

## Change and cost

New sources with a ready runtime used to decode its manifest and validate its
Wasm image twice, once in selection and once on the compiler thread. The selector
now transfers that immutable metadata/image to the existing configuration slot.
Instruction IR stays thread-local; later compiler threads reuse the shared view.

The seed moves the existing image owner and Arc metadata; it adds no Wasm copy,
source-keyed process cache, readiness cache or permanent retention root. The
existing configuration lifetimes and private 512 MiB unit bound remain. A failed
frontend request releases its seed. Whole linking, explicit linking, source hits,
compiler/engine identities and unit formats keep their existing behavior.

Native IR, lowering, generated runtime and unit formats are unchanged; generic
acquisition passes an empty seed. RSS includes code, live data, capacity and GC
garbage; reduced allocation traffic did not produce a measured RSS reduction.

## Validation

The library check and three focused CLI tests pass (normal test262 profile):
native source replay/invalidation, automatic linking, and JS native-code replay.
They cover strict rejection, recursive nullable classes, explicit link modes,
fuel compatibility and damaged/unavailable caches. New assertions require one
manifest load phase for a ready-runtime source miss and none for its source hit.
Binarytrees outputs match exactly at 6, 15 and 18. The prepared distribution
works with an empty private cache without copying runtime artifacts there.
The seeded linked path also passes the binary/text encoder comparison.

All five runnable examples emit byte-identical whole Wasm and stdout. Their
common-host instruction counts below differ by less than 0.05%; Navier–Stokes
keeps its existing allocation-length bounds rejection. Release ThinLTO linking
hit stale incremental-symbol failures; clearing only this crate’s generated
incremental artifacts produced the successful release build.

No checkpoint gate, full corpus or Test262 run. Test262 does not exercise this
strict frontend/cache path; optional lane-check smoke directories remain
`language/statements/class` and `language/expressions/class`.

## Measurements

CPU 14 under both documented locks, three fresh-process samples per row and
separate `perf stat -e instructions:u` samples. Initial batches were repeated
in alternating before/after order because host timing varied substantially.
Paired medians follow; source and binary identities and compact numeric data
are in [native-ts-metadata.json](benchmarks/native-ts-metadata.json). Before is
`0f5ae476` (compiler sources identical to `9438d22c`). The main probe
`ferroscript-main-8b7618cf` still rejects this source with `unknown type alias`.

The release configuration uses `agent-cargo.sh` with worktree-local profile
overrides, because the wrapper fixes its profile instead of accepting
`--release`. Overrides inherit release, use ThinLTO and set opt-level 3 for the
root and every package (including JAWSM). The candidate is this worktree’s
`target/release/ferroscript`;
its embedded source identity was checked against the committed compiler bytes.

Empty removes the private cache. Cold retains a ready shared runtime and
removes source units. Warm primes the source without a shared runtime (whole).
Runtime-warm primes both (linked). RSS is MiB; arrows are before → after.

| Stage | Input | Wall s | Peak MiB | Minor faults | G instructions |
| --- | ---: | ---: | ---: | ---: | ---: |
| empty | 15 | 1.759 → 1.699 | 107.5 → 112.3 | 19,603 → 20,025 | 16.362044 → 16.359940 |
| empty | 18 | 2.587 → 2.192 | 146.2 → 163.7 | 36,581 → 37,305 | 25.694279 → 25.693175 |
| cold | 15 | 0.086 → 0.083 | 53.8 → 55.4 | 6,079 → 6,011 | 1.062447 → 1.056446 |
| cold | 18 | 0.617 → 0.609 | 116.2 → 117.8 | 22,132 → 22,009 | 10.593993 → 10.587967 |
| warm | 15 | 0.055 → 0.055 | 18.7 → 19.4 | 2,410 → 2,413 | 0.918491 → 0.918492 |
| warm | 18 | 0.624 → 0.567 | 86.5 → 87.2 | 19,776 → 19,775 | 10.249148 → 10.249145 |
| runtime-warm | 15 | 0.090 → 0.091 | 23.3 → 24.0 | 3,234 → 3,240 | 0.883671 → 0.883675 |
| runtime-warm | 18 | 0.577 → 0.807 | 85.6 → 86.0 | 19,177 → 19,170 | 10.415184 → 10.415190 |

Cold preparation saves 6.00M instructions at 15 (0.565% of the whole process)
and 6.03M at 18 (0.057%), repeated in the initial batches. Paired fault medians
fall by 68 and 123. Cold RSS rises by 1.6 MiB, within observed host variation;
no RSS improvement is claimed. Warm instruction counts are unchanged.

Wall medians are not evidence of an execution change: linked-warm input 18
ranges overlap at 0.575–0.967 s before and 0.580–0.970 s after, while both
use 10.415G instructions. Whole/linked layouts also differ; comparisons across
link modes are not attributed to this patch.

Output-checked PLB harness, source units cleared per Ferro invocation, shared
runtime retained; `--ferro` explicitly selects the candidate. Other engines
are fresh processes. Instructions are separate matched-policy perf runs;
native counts use the paired run of the identical prepared source.

| Engine | Input | Wall s | Peak MiB | Minor faults | G instructions |
| --- | ---: | ---: | ---: | ---: | ---: |
| ferro-native | 15 | 0.087 | 60.8 | 5,986 | 1.056 |
| ferro-ts-hints | 15 | 0.741 | 76.9 | 9,201 | 10.513 |
| ferro-js | 15 | 0.583 | 78.5 | 10,664 | 10.800 |
| ferro-native | 18 | 0.721 | 123.0 | 21,994 | 10.588 |
| ferro-ts-hints | 18 | 6.562 | 256.8 | 55,874 | 110.740 |
| ferro-js | 18 | 6.965 | 269.8 | 59,542 | 116.000 |
| quickjs-ng | 15 | 1.142 | 31.3 | 7,564 | 13.717 |
| deno | 15 | 0.161 | 95.4 | 11,512 | 1.347 |
| quickjs-ng | 18 | 12.695 | 259.4 | 65,971 | 145.159 |
| deno | 18 | 0.839 | 261–550 | 54,252 | 11.259 |

Deno input-18 RSS is bimodal; the range of three repeats is shown.
Warm default native source-cache rows above are 0.055 s / 19.4 MiB at 15
and 0.567 s / 87.2 MiB at 18. Those existing cache benefits predate this patch.

Three separate diagnostic runs per phase, medians in ms (counters enabled):

| Stage | Input | TS/Wasm prepare | Wasmtime compile | Execute only |
| --- | ---: | ---: | ---: | ---: |
| empty | 15 | 93.3 | 1404.7 | 47.1 |
| empty | 18 | 96.8 | 1404.8 | 551.4 |
| cold | 15 | 28.8 | 4.3 | 47.2 |
| cold | 18 | 27.8 | 4.3 | 583.4 |
| warm | 15 | 0.0 | 0.0 | 45.6 |
| warm | 18 | 0.0 | 0.0 | 543.7 |
| runtime-warm | 15 | 0.0 | 0.0 | 49.1 |
| runtime-warm | 18 | 0.0 | 0.0 | 574.6 |

Whole-module compilation takes about 1,405 ms; the linked program takes
4.3 ms with its runtime ready. Runtime compilation dominates the cold cost,
although the two module layouts prevent treating subtraction as an exact
decomposition. A source hit skips checking, lowering and Wasmtime compilation.

Common-host example instructions, before → after:

- `hybrid.ts`: 15,623,047 → 15,621,838.
- `loop.ts`: 15,628,973 → 15,622,621.
- `records.ts`: 15,626,910 → 15,628,381.
- `retained.ts`: 15,702,342 → 15,701,441.
- `roundtrip.ts`: 15,626,112 → 15,621,427.

## Rejected experiment and next step

Disabling native inlining shortened cold compilation but increased warm
instructions by 12.5% at 15 and 11.8% at 18; input-18 wall rose from 0.576 s
to 0.756 s (CPU 15, three samples). It was removed. The module clone is COW
and measured 0.1 ms, so it was left alone.

An empty runtime cache still pays whole-module compilation. Distributing
`ferroscript precompile` output remains the cheap first-run improvement; native
mode demonstrably consumes it. Further runtime reduction needs profiling of
helper reachability and startup semantics while preserving execution speed.
The integrator should run lane-check and merge gates. Raw samples and logs
remain under `target/native-owned/`; prior measurements remain in
`benchmarks/native-ts-cache.json` and `benchmarks/native-ts-auto.json`.
