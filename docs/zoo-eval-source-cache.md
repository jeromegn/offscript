# Probe dynamic-unit caches before decoding

Based on `ee40188e`. The existing eval-only tier 0 policy stays opt-in;
ordinary scripts and native/lazy/tiered selection keep their current defaults.
This host-side change also benefits eager dynamic code.

## Cost and implementation

For every eval or Function request, the guest stages UTF-16 source in linear
memory. Previously the host allocated and decoded its parameters/body into Rust
Strings, hashed the UTF-8, then checked the linked-unit and expression caches.
Every hit repeated that work. Comment-prefixed evals also copied their entire
UTF-16 body into a temporary vector to discover they were not regexp literals.

The Store-local reuse key now hashes borrowed little-endian UTF-16 bytes before
decoding: kind/caller flags (i32), parameter byte length (u64), parameters, body.
Including the parameter boundary distinguishes `Function('x', '/*a*/return x')`
from `Function('x/*a*/', 'return x')`. Exact source, all caller flags and all
constructor kinds remain distinct. Valid UTF-16/UTF-8 source correspondence is
one-to-one; a hit can only reuse previously accepted source. Misses retain
decoding, validation, compilation and linking. Modules retain host resolution
and canonicalization and never enter these reuse maps. Scope objects still
arrive at each invocation; cached code does not capture a previous caller.

The value-only regexp path precedes hashing and keeps its handling of raw
surrogate units. A two-unit probe rules out `/*` and `//` without allocating the
temporary vector. The initial experiment hashed before this path and added
1.29% to a small regexp control; the final ordering removes that work. Final
small/large regexp controls are +0.081% / +0.0006% against own before.

No new source copy, cache, persistent key or Store field is introduced.
The measured State layout remains **768 bytes**. Existing linked-unit release,
source/closure lifetimes and bounded expression cache (128 entries / 1 MiB)
are unchanged. The hash format exists only within a live Store, so no unit
format or persistent cache identity changes. No lazy-cache version bump is
needed. Hashing now reads two bytes per ASCII unit on misses rather than one;
the fixed-work controls below measure that tradeoff.

## Release measurements

Own before: `target/zoo-eval-key/ferroscript-before`, SHA-256
`4a3c83b1f5207ff8e8c74c337f72ba1334dfe164c82ce2e17a08bcf778939bf0`.
Final: `target/zoo-eval-key/final/ferroscript-final`, SHA-256
`2c2b133a1b7469c76d6ed5418ca5f3554613b90283bd44f67eae43272428bed8`.
Final CLI **81,416,176 bytes**, **632 bytes / 0.00078%** above own before.
Build: `scripts/agent-cargo.sh rustc --release --bin ferroscript`; the wrapper's
`build --release` combines incompatible Cargo profile switches. No build or
agent scripts changed. Frozen main is probe `3759cba8`; its differences also
include integrated work, so own before isolates this change.

Three repetitions, instructions on CPU 24, one compiler/worker. Every exact
binary/configuration is primed untimed before measurement. Source microcases
have warm ordinary-unit caches and a fresh Store per process: first dynamic
eval misses, the other 63 reuse it. Each checks checksum 2688. Padding is
approximately 1 Mi UTF-16 units before `({value:42})`; dense repeats `日本語😀`,
mixed4 repeats `éxxx`. Median whole-process **G instructions**, eval tier 0:

| Source shape | Own before | Final | Saving |
| --- | ---: | ---: | ---: |
| ASCII comment | 2.251568 | 1.527830 | 32.14% |
| Unicode front | 2.643419 | 1.770916 | 33.01% |
| Unicode tail | 2.492597 | 1.768787 | 29.04% |
| Dense Unicode | 5.297939 | 1.797777 | 66.07% |
| Mixed4 Unicode | 3.639908 | 1.564316 | 57.02% |
| Space inside expression | 1.802132 | 1.548547 | 14.07% |
| Leading spaces | 2.892735 | 2.639086 | 8.77% |

Eager mode reproduces the large comment-case savings. Small cases use 8,192
evals of 16/256-unit padding; both native linked-unit hits and data-only
expression hits improve. The 4 Ki-unit matrix also passes all checksums.
The [machine-readable receipt](benchmarks/zoo-eval-source-cache.json) preserves
samples and controls. Raw logs, generated scripts and intermediate cohorts are
under `target/zoo-eval-key/`; only `final/` denotes the final binary cohort.

Cold means empty ordinary-unit caches with a ready runtime; warm adds cached
units. Three interleaved repetitions, CodeLoad scores on CPU 15 under both
host measurement locks. Host shared; scores vary. Fixed pair subtracts a
zero-eval driver. Page uses dom-shim + base with `run --tiered`.

| Control, G instructions | Before cold / warm | Final cold / warm |
| --- | ---: | ---: |
| Fixed CodeLoad, eager | 5.267115 / 5.307462 | 5.267040 / 5.307536 |
| Fixed CodeLoad, flag | 0.237327 / 0.276314 | 0.237420 / 0.276503 |
| Page, eager eval | 1.152009 / 0.343502 | 1.151946 / 0.343503 |
| Page, flag | 1.152107 / 0.343520 | 1.151491 / 0.343507 |
| Startup, eager eval | 0.101763 / 0.026387 | 0.101790 / 0.026389 |
| Startup, flag | 0.101831 / 0.026403 | 0.101811 / 0.026401 |
| JSON/template, eager | 5.066296 / 4.970491 | 5.066155 / 4.970586 |
| JSON/template, flag | 0.244553 / 0.110485 | 0.244843 / 0.110662 |

Unique CodeLoad work stays effectively flat: final flag adds **0.039% cold /
0.068% warm** net instructions; JSON/template adds **0.12% / 0.16%**. This
change optimizes repeated source, not unique-source compilation. CodeLoad
scores before -> final are eager **322 -> 323 cold / 316 -> 321 warm**, flag
**3415 -> 3390 / 3404 -> 3475**; QuickJS scores **16827 / 18555**. Final fixed
flag instructions are still **2.21x / 2.58x QuickJS**.

## Memory, correctness and remaining work

Lower allocation traffic does not establish a resident-memory improvement.
Large-source least peak RSS changes by less than 3 MiB. Fault changes vary by
shape (ASCII decreases, dense Unicode increases); there is no general fault
reduction claim. Page and startup retain their floor. Fixed and adaptive
CodeLoad memory samples represent different workloads and must not be pooled.

The final release passes **32/32** semantic cases at eager and eval-only
0/2/inf. The focused native-caller Rust policy check passes both 2 and inf;
the earlier full library run passed **470 tests**, 22 ignored. Final whole
modules pass **6/6** in default/unoptimized options. Final linked selections
pass **18 cases** at encode-checked threshold 2 (**971 entries / 221
compilations**) and 18 independently linked cases at inf. No Test262 was run.
The fixture checks fresh identity, isolated/mutable caller scopes, strictness,
direct/indirect kinds, Unicode/NUL, parameter boundaries, source reflection,
invalid syntax and raw-surrogate regexp fallback after cache population.
All twelve portable setup/run Wasm controls are byte-identical to own before.
Six native Zoo instruction controls stay within **0.0015%** of own before;
the flag controls stay within **0.0040%**. Main comparisons also include other
integrated changes and are retained separately in the receipt.

Guest UTF-16 staging, complete hashing, leading-whitespace probing and host
crossings remain linear per request. Unique-source decoding/parsing, native
fallbacks, interpretation and promotion remain. Surviving closures still retain
their required source/scope. Avoiding guest staging would require a different
bridge contract; this change supplies no evidence for that architectural step.
The prior [all-Zoo policy study](zoo-eval-tier0-results.md) still supports keeping
eval tier 0 opt-in because of the Gameboy/zlib promotion tradeoff and no OSR.

Reproduce source cases with explicit binaries:

```sh
python3 bench/tier0/eval-source-cache.py --cli target/release/ferroscript \
  --label after --cpu 24
```

The [frozen policy refresh](zoo-eval-source-cache-validation.md) records all
17 scores, first use and corrected runtime-primed page private-memory samples.
The later [compiler arena retirement](zoo-compile-arena-retirement.md) is a
separate measured fix for the lane's whole-module Crypto compile-RSS rejection.
