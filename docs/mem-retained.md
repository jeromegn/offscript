# Revert mapped native names; preserve startup CPU

Merged `test262/trunk` at `a6b599e1`, then reverted `702206be` in
`7bf2b311`, as requested by the integrator. Optional engines and fixed entry
templates retain their process-lifetime roots. No allocator policy changes.

## Decision

The rejected change saved 151,956 requested live malloc bytes and about
156 KiB private dirty, but added 0.93% whole-process startup instructions and
1.24% cycles in its original seven-pair measurement. That violates the rule
against trading startup CPU for private-memory savings below about 1 MiB.
The revert restores owned packed native names and removes mapped-source TLS,
range validation, retained CodeMemory owners and mapped/owned lookup dispatch.
It restores the preceding allocation/lifetime behavior and serialized format.
No cache identity bump is required.

## Fresh attribution

Release Bowser-config probe, Linux/glibc, warmed caches, CPU 14 under the host
measurement lock. Scratch, matched binaries, logs and diagnostics are under
`target/revert-names/`. Instrumented holds/trims are excluded from performance
runs. Diagnostic interposers live under `target/private-resident/` and
`target/private-floor/` from preceding sessions.

Matched control is `a6b599e1` (mapped names); candidate is `7bf2b311`
(owned names). Fresh output/idle diagnostic:

| print(0), KiB | Control | Revert |
| --- | ---: | ---: |
| Live private dirty | 3,688 | 3,848 |
| Live glibc allocated arena chunks | 2,241 | 2,242 |
| Free arena capacity | 263 | 266 |
| Other malloc mappings | 0 | 148 |
| Private dirty after teardown + idle | 2,168 | 2,180 |

The principal arena has 2,200 / 2,216 KiB private dirty; non-arena/non-name
mappings account for the remaining 1,488 / 1,484 KiB. Logical allocated/free
arena bytes cannot be independently assigned to resident pages. The restored
name mapping accounts for 148 KiB. Additional live-checkpoint trim reclaimed
no pages. Instrumented requested malloc live/peak: 1,996,189 / 2,004,174 B
control; 2,147,975 / 2,155,960 B revert. Both warmed malloc peaks are only
about 8 KiB above live bytes; neither demonstrates a large temporary spike.
Startup allocation traffic rises from
3,444,008 to 3,961,881 B. The measured private increase is the intended cost of
removing the startup regression, not a memory improvement.

Seven matched whole-process print pairs: instructions 64.955M / 64.348M
(**−0.93%**), cycles 33.384M / 33.545M. Seven Bowser preparation-window
pairs: base instructions 892.997M / 889.314M (−0.41%), cycles
506.117M / 510.267M; TypeScript instructions 1,355.396M / 1,349.397M
(−0.44%), cycles 875.686M / 885.315M. Instructions improve consistently;
this batch does not establish a cycle/wall-time improvement.
A post-validation repeat reproduces startup instructions 64.946M / 64.352M
and cycles 42.700M / 42.745M (essentially flat). Five new preparation pairs:
base instructions 893.029M / 889.241M, cycles 509.076M / 506.531M;
TS instructions 1,355.405M / 1,349.406M, cycles 912.512M / 903.071M.
Preparation cycle deltas change sign between batches; no stable cycle
regression is demonstrated. Instruction reductions repeat consistently.

Seven interleaved `rss-measure.py` runs, control/revert: peak KiB print
31,928 / 32,720; base 61,892 / 62,640; TS 85,924 / 86,084.
Median user+sys ms: print 12.82 / 13.25; base 143.56 / 140.76;
TS 237.15 / 233.23. RSS differences are below the host noise bound.

Seven-run `vs-quickjs.py`, revert / QuickJS-NG:

| Workload | Wall seconds | Peak MiB |
| --- | ---: | ---: |
| print(0) | .015 / .002 | 31.7 / 3.5 |
| base preparation | .139 / .173 | 60.7 / 35.0 |
| TS preparation | .235 / .254 | 83.7 / 66.2 |
| CLI page | .170 / .183 | 64.6 / 35.1 |

External main symlinks still resolve to `52039e5e`; separate seven-run
main batch: print .014 s / 31.9 MiB; base .140 / 60.7;
TS .234 / 84.5; page .179 / 64.2. Three preparation-window pairs against
external main show base 895.497M / 889.376M and TS
1,351.707M / 1,349.342M instructions. These external comparisons also include
trunk changes and cannot isolate the revert.

These are warmed runtime measurements. They do not attribute a cold native
compilation peak, and peak RSS includes shared/reclaimable file-backed pages.
The owned runtime image is already absent from this consumer path: the probe
uses `RuntimePreparation`. Optional-engine/template roots remain unchanged.

## Larger immutable metadata investigation

`vendor/wasmtime/src/runtime/module.rs::Module::from_parts` decodes
`CompiledModuleInfo`, `CompiledFunctionsTable` and `ModuleTypes`, then calls
`register_and_canonicalize_types`. The latter registers engine signatures and
mutates both module/type tables to replace module-local type IDs with engine
IDs. `EngineCode` retains these tables for runtime reflection and lookup.
Consequently they cannot simply borrow the portable serialized tables while
keeping their present representation. A correct mapped representation needs
immutable artifact tables plus separate engine-specific type references, or a
mapped table with a cold mutable fallback. Merely sharing an Arc to the
original portable tables is insufficient, especially across engines.

The existing histogram's largest relevant individual allocations were function
locations 71,344 B, module metadata 66,432 B, function types 65,168 B and Wasm
subtypes 56,448 B. These four allocations total 259,392 B, not a demonstrated
1 MiB saving. The function-location table is immutable after construction and
is the least coupled prototype candidate; its source already notes direct ELF
sections as the desired representation. It currently consists of postcard-
decoded maps of namespace IDs, starts, sparse indices, function locations and
source locations. An aligned, fixed-width artifact layout could eliminate both
allocation and decoding, but needs cache invalidation, checked ranges and
unchanged forward/reverse lookup semantics. No such format change is included
in this session, and no new mapping win is claimed.

## Validation

Two `decoded_module_strings` Rust tests pass, as does
`quick_units_link_serialize_and_run` and the single `tier0-eval-release` JS
regression. Test262 `built-ins/RegExp/prototype/test`: 90/90 variants pass
at ordinary and `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1` settings. This is the
suggested Test262 selection for lane-check. Release probe/CLI builds use only
`scripts/agent-cargo.sh rustc --release`; tests use the required wrappers.
`git diff --check` and `scripts/agents.py check --path .` pass. No checkpoint
gates, full corpora or full Test262 runs were performed. Probe ELF shrinks
60,488 B (0.096%); CLI shrinks 40,504 B (0.047%).

## Remaining costs and next step

This session removes a rejected CPU regression; it does not meet the 25 MiB
startup peak or 2 MiB live private-dirty targets. Restoring owned names increases
live private memory by the amount previously saved. Freed allocator capacity
is bounded by the existing idle-release policy; trimming again at the live
checkpoint did not reclaim the remaining live buffers.

Next: prototype a fixed-width mapped function-location section and measure
whole-process instructions before extending it to module/type tables. Keep
engine-specific type canonicalization separate and keep optional engines and
fixed templates strongly resident. Reject any sub-1 MiB private saving that
costs startup/preparation CPU. A larger coordinated metadata format is a lead,
not an established resident-memory improvement.
