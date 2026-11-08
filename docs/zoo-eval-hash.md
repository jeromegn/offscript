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
The runtime-isolation unit test and filtered tier 0 checks are recorded in the
lane handoff when complete.

Raw measurements: `target/zoo-release/hash-fixed-agent/`; normalized artifact
comparison: `target/zoo-release/compare-wasm.json`. Release measurements and the
six Zoo instruction drivers are in the lane handoff. This is a small compile
path improvement; the remaining native compilation gap described in
[zoo-eval-release.md](zoo-eval-release.md) remains much larger.
