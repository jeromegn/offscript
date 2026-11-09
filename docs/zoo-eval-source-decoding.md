# Dynamic-source decoding

Follow-up to the existing opt-in [eval policy](eval-tier0-policy.md), based on
`4fa1617b`. Execution policies, thresholds and generated unit formats are
unchanged. This host-side improvement also applies to eager dynamic code.

## Cost and change

Every eval/Function request exports UTF-16 source, then decodes it before the
linked-unit lookup. Previously, the first non-ASCII unit discarded the narrowed
prefix's work, materialized a complete `Vec<u16>`, and allocated another String
while the prefix buffer was still live. Cached units paid this again on every
call. For N units this included a 2N-byte temporary copy, a second output
allocation, and another pass over the already narrowed prefix.

The decoder now keeps the prefix buffer and decodes only the remaining units.
Sparse Unicode resumes four-unit ASCII narrowing. A bounded 32-unit density
probe selects streaming decoding for dense Unicode; both paths validate
surrogate pairs. An initial bulk-only experiment regressed the dense workload
by 48%; that version was discarded. Neither path retains another representation
or adds a cache. Output capacity still grows geometrically when UTF-8 expands.

## Release measurements

Own integrated before binary: `target/zoo-eval-followup/ferroscript-integrated`.
Final binary: `target/release/ferroscript`, SHA-256
`3a106bab907efe9e8b047a0dcdea30e8d8c71234e5362179a13718cface96b1f`.
Frozen main is `/data/ferro-agents/probes/ferroscript-main-3759cba8`.
Final CLI size is **81,356,272 bytes**, **5,984 bytes / 0.0074%** above the own
before binary. Build uses `agent-cargo.sh`'s existing `rustc --release`
passthrough under the build lock/scope because its `build --release` combines
incompatible Cargo profile switches. No build scripts or settings changed.

CPU 24, three samples, instructions primary; no wall-time claims. The host is
shared. Each binary/configuration primes its runtime and script unit untimed.
Warm module caches, fresh Store per process; each process evaluates one source
64 times and checks checksum 2688. Its first eval creates the dynamic unit;
the other 63 reuse it. Padding is 4096 or approximately 1,048,576 UTF-16 units
in a comment before `({value:42})`. Front/tail add `日本語😀` at the start/end
of ASCII padding; dense padding repeats that sequence. The dense UTF-8 source
is larger, while the exported UTF-16 length is equivalent.

Median whole-process **million instructions**, eval tier 0 enabled:

| Padding | Shape | Main | Own before | Final | Saving vs own |
| --- | --- | ---: | ---: | ---: | ---: |
| 4 Ki units | ASCII | 97.582 | 97.963 | 98.055 | -0.09% |
| 4 Ki units | Unicode front | 105.916 | 106.296 | 99.745 | 6.16% |
| 4 Ki units | Unicode tail | 107.603 | 107.921 | 99.132 | 8.14% |
| 4 Ki units | Dense Unicode | 111.382 | 111.955 | 110.156 | 1.61% |
| 1 Mi units | ASCII | 2250.949 | 2251.151 | 2251.267 | -0.005% |
| 1 Mi units | Unicode front | 4278.505 | 4278.512 | 2643.226 | 38.22% |
| 1 Mi units | Unicode tail | 4681.362 | 4681.504 | 2492.336 | 46.76% |
| 1 Mi units | Dense Unicode | 5622.863 | 5623.874 | 5284.410 | 6.04% |

Eager eval gives the same result: large front **4278.036 -> 2642.622M**, tail
**4680.883 -> 2491.828M**, dense **5623.134 -> 5283.884M**. ASCII controls add
at most 0.11% against the own binary. These are decoding savings, separate
from the much larger earlier eager-to-tier-0 policy gain.

Large flag-process minor faults, own before -> final: front **6975 -> 6132**,
tail **6970 -> 6132**, dense **8242 -> 7089** (12.0–14.0% fewer). Main is
**7052 / 7044 / 10436** respectively; differences from main also include other
integrated work. Peak RSS does not establish a reduction: the large flag
processes remain around 49–53 MiB and allocator retention/layout varies.
Avoiding temporary copies does not by itself prove lower resident memory.

Raw evidence and the reproducer are in `target/zoo-eval-followup/`: final
`decode-final.json`, own `decode-before{,-dense}.json`, main
`decode-main{,-dense}.json`, and `decode-bench.py`.

## Correctness

The final release passes **32/32 CLI cases**: eight semantic fixtures each in
eager mode and eval-only thresholds 0, 2 and inf. These include Unicode text,
templates, function source reflection, caller scopes, strict/mapped arguments,
all constructor kinds, asynchronous completion, escaped closures and dynamic
unit release. `eval-unicode-source.js` guards dynamic construction for the
whole-module runner. The Rust decoder check covers every four-unit alignment,
BMP/non-BMP/NUL characters, resumed ASCII runs and malformed surrogate pairs.

## Remaining work

Exporting source still copies it into guest staging on each eval, and the host
still decodes/hashes it before checking the linked cache. The remaining ASCII
control costs 2.25G instructions for 64 large evals. Checking the existing cache
before UTF-8 materialization is a supported next investigation; it needs a
source-key encoding change and equivalent scope/flag coverage. Unique-source
parsing, bytecode generation and native fallback/promotion costs also remain.

This change does not resolve the Gameboy/zlib promotion tradeoff documented in
the [all-Zoo study](zoo-eval-tier0-results.md). Keep eval tier 0 opt-in.
