# Frozen runtime override lookup cost

CodeLoad's native-lazy profile spent 2.64% of sampled instructions hashing
`FunctionKey` with std's SipHash. Every frozen function lookup checks a small,
per-unit override map, including lookups during compiler passes over runtime
signatures. Deferring functions creates many small units and repeats this work.
The map's keys are compiler-issued SlotMap identities, not JavaScript strings.

Use `foldhash::fast::RandomState` for that private map, matching the existing
function-name index. The change adds no cache, lookup layer, wrapper, copy or
retained root. Buckets, values, copy-on-write mutation, SlotMap validation and
unit lifetime are unchanged. Map iteration remains unordered; all-function
reads retain the frozen key order. There is no execution-policy or unit-format
change, and this optimization also applies to ordinary native compilation.

## Focused evidence

Three interleaved fixed Closure+jQuery pairs, setup-only instructions subtracted,
CPU 24, one compiler/Rayon thread, each binary/configuration primed untimed.
These first results use matched **agent test262-profile** binaries, not release:

| Native lazy eval | Before | After |
| --- | ---: | ---: |
| Net instructions, G | 4.763307 | 4.640327 |
| Least peak MiB | 85.8 | 87.2 |
| Median minor faults | 11,404 | 11,436 |

Instructions fall **2.58%**. No resident-memory improvement is established;
the small RSS difference is below the host's approximately 3 MiB noise floor,
and faults are essentially unchanged. Eager pair instructions change by only
0.06% (7.727618G to 7.722774G), within noise. Wall/CPU measurements from this
unquiet core are not used as speed evidence.

Both binaries emit 47 units totaling 347,520 bytes. Their complete contents
match after stripping nondeterministic Wasm `name` sections; code, imports,
data and other custom metadata match exactly. The same CodeLoad random-number
seed is used. The new binary also passes the native-lazy CLI regression with
one-function and 64 KiB batches and binary/text encode checking, and its
whole-module JS regression passes in both compiler configurations.
The runtime-isolation Rust unit test passes. The encode-checked threshold-2
corpus filter passes all four cases across the two compiler configurations,
with 106 interpreter entries and 17 compilations. The independently linked
threshold-inf filter also passes all four cases, with zero regressions. No
Test262 was run.

## Release verification

Same frozen release control and rebuilt release candidate, three interleaved
repetitions, CPU 24, one compiler/Rayon thread, runtime and top-level unit
caches primed untimed. The hasher change reduces lazy pair instructions
**3.452481G → 3.338490G (-3.30%)**. Eager changes only **5.188583G →
5.183025G (-0.11%)**. This confirms the compile saving in the shipping profile.
Least lazy peak RSS is **76.29 → 76.34 MiB**, faults **11,072 → 11,103**;
there is no measured memory benefit. The release CLI shrinks by **1,472 bytes**
(81,040,752 → 81,039,280). There is no generated Wasm size increase.

The rebuilt flag-on release uses **36.24% fewer instructions** than the frozen
main `8b7618cf` in the same repeat (5.236302G → 3.338490G). This includes the
larger preexisting deferral saving; it is not the hasher's isolated benefit.
It still needs **31.1 times** QuickJS's fixed-pair instructions.

Three interleaved CodeLoad score runs under both CPU-14 locks give medians
**372 → 393** (+5.65%), with overlapping ranges **364–386 / 368–400**.
The host is shared; fixed-work instructions provide the stronger evidence.

## Zoo execution check

The six perf-gate drivers use the gate's unchanged deterministic driver and
iteration counts, two repetitions, setup-only counts subtracted, CPU 24.
Runtime and native modules were prepared untimed per binary/configuration.
This runs the instruction workload, not the full gate. All twelve emitted
setup/run Wasm modules are byte-identical across the two release binaries.

| Workload | Before, G instructions | After, G instructions | Change |
| --- | ---: | ---: | ---: |
| raytrace | 1.433468 | 1.433473 | +0.0004% |
| richards | 1.047438 | 1.047448 | +0.0010% |
| navier-stokes | 2.240786 | 2.240792 | +0.0003% |
| deltablue | 1.247503 | 1.247503 | +0.0000% |
| splay | 1.884977 | 1.884976 | -0.0001% |
| crypto | 1.298261 | 1.298331 | +0.0054% |

The largest instruction change is **+0.00545%**, within measurement noise.
The optimization changes compiler lookups, leaving guest execution and
emitted code unchanged. Raw counts are `target/zoo-release/hash-zoo/`.

Raw measurements: `target/zoo-release/hash-fixed-agent/` and
`hash-fixed-release/`; normalized artifact comparison:
`target/zoo-release/compare-wasm.json`. The six Zoo instruction drivers and
CodeLoad score comparison are recorded in the lane handoff. This is a small
compile path improvement; the remaining native compilation gap described in
[zoo-eval-release.md](zoo-eval-release.md) remains much larger.
