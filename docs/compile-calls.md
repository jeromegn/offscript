# Cheaper calls in the quick tier

This lane starts at `be4c284f` and merges `test262/trunk` through `c9653a97` (including `f4d574d4` and `157dfd4f`).
The fixture is `/data/ferro-agents/bench/youtube/dom-shim.js`, YouTube's
2.6 MB `base.js`, and `bench/workloads/page-youtube-base/bench.js`, concatenated
in that order. All measurements below compile the complete unit, rather than
an extracted function. The source compiler uses its shipping passes. Wasmtime
uses `OptLevel::None`, the backtracking register allocator, no inlining, no
fuel, and epoch interruption, matching Bowser. Runtime compilation uses the
normal optimized runtime. This lane does not change Bowser.

## Cost model and implementation

The original unit has 36,777 defined functions, 3,572,758 operators and 496,972
direct calls, of which 438,108 target imports. Its generated CLIF has 1,268,266
GC-slot address calculations, 309,474 GC spill stores and 949,698 reloads:
about a quarter of its 10,322,097 instructions. A small per-call cost matters
at this frequency. There is also a fixed cost to compiling each adapter.

`src/call_adapters.rs` recognizes exact legacy JSArgs adapter bodies with four
or six scalar argument slots, grouped by width and the mask of slots read.
It compares the existing instructions without constructing a temporary tree.
Each occupied shape gets one unit-local adapter. Function objects keep their
original code-table indices, source records, identity, metadata and length.
The generic dispatcher publishes that index immediately before dispatch; the
shared adapter snapshots it before reading arguments and dispatches through
the original scalar or wide table. Nested calls cannot change that snapshot.
Directly referenced entries, nonmatching bodies, and runtime builtins retain
the general path. Whole-module WAT consumers may add calls by function name
in their finalization hook, so only units remove the named legacy entries.
This removes 14,279 functions from the original fixture. Shape enumeration,
replacement and import annotations use deterministic ordering.

`src/late_cleanup.rs` removes redundant ToBoolean/logical-not wrappers feeding
branch truthiness tests, tracks negation parity, and reuses the existing i32
comparison lowering. Strict tests against the three immediate constants use
`ref.i31`/`ref.eq` only when the producer is already known to be an eqref.
Arbitrary anyrefs keep the helper: internalized host references need not be
eqrefs. Expressions are evaluated once, with no user coercion added.

Cached named-property and method reads remain in the optimized runtime. A
unit-local helper experiment saved two caller CLIF instructions at 98,766
sites (61,836 named reads and 36,930 method reads), but the local helper is
compiled at the unit's `OptLevel::None`, rather than the runtime's optimized
level. Quick-tier Zoo measurements found substantial runtime regressions,
including 12.9% for Richards and 11.0% for DeltaBlue. Named-only and method-only
variants each regressed Richards. The experiment is rejected; its data and
source patch are retained for review. Seven shared adapter shapes remove
14,279 function definitions without this localization.

## Non-collecting proof and enforcement

The proof is over encoded Wasm, not runtime helper names. It is implemented
in `vendor/wasmtime-environ/src/non_collecting.rs`. A definition qualifies only
if every operator is in a closed whitelist and every direct callee qualifies.
The whitelist admits scalar arithmetic, fixed loads/stores, forward control,
i31 operations, GC field/element access, reference tests/casts and select.
It rejects allocation, grow, throw, loops, indirect/reference calls, unknown
operators and imports without a checked requirement. Cycles are rejected.
Copying and mark-compact access barriers do not collect; the generational
write barrier only dirties a card-table byte. DRC and other collectors are
excluded because dropping a reference can re-enter host code.

The iterative DFS decodes each needed function prefix once, stops at the
first disqualifying operation, stores two-byte states/work bounds and borrowed
body slices, and does not build per-edge maps or vectors. Both its explicit
stack and each proven transitive execution are bounded by 1,024 operators.
Repeated calls count repeatedly, so an acyclic graph cannot hide exponential
work. Imported proofs have the conservative bound 1,024; a wrapper calling
such an import generally cannot itself qualify. This loses opportunities but
preserves the work bound.

Epoch and call hooks in Wasmtime 50 receive `StoreHookState`, which provides
`AsContext` but deliberately does not provide `AsContextMut`. Safe hook code
cannot mutate Wasm state, collect this Store, or reenter Wasm. This is also
why a shared adapter can read its integer dispatch channel as its first Wasm
operation. The emitted unit declares `offscript.non-reentrant-entries.v1`;
guest-debug hooks with mutable Store access, and collector prologues outside
the three supported moving collectors, are rejected for that ABI. Compiling
without scalar call-argument optimization retains the general entry path.

Proven bounded definitions omit their entry epoch checks as a compile/runtime
cost optimization. Loops and recursion retain interruption checks. A caller
still observes an expired epoch; a bounded leaf can delay it by at most the
stated finite work. Fuel, guest debugging, wmemcheck, and backends without the
matching lowering disable non-collecting facts. The ordinary Wasm validator
must still accept the module before generated code executes; the effect
analysis is not a validator.

A runtime manifest records the proven exported functions (manifest version
11). A unit emits packed function-import indices in the custom section
`offscript.non-collecting-imports.v1`. These are requirements, not trusted
assertions about an arbitrary import. Instantiation checks each actual
callee's compiled proof flag. Host functions and component trampolines have
flag zero. A collecting replacement or host substitution is rejected before
module registration, funcref filling, start execution or InstancePre root
retention. The raw-instance check remains a backstop. Func pointers are read
only while borrowing their owning Store, after ownership/type validation;
a Linker can outlive a Func's original Store. Serialization preserves the
actual function flags. Native artifact versions 2/3 reject the prior Store
context/function-metadata ABI before decoding; that ABI version also enters
cache keys. The native function cache keys the lowered CLIF. All ordinary
call memory effects, including mutations and aliasing, remain intact.

Cranelift marks proven direct calls, including direct Wasm imports lowered to
native indirect calls. Its safepoint liveness pass still propagates ordinary
uses and definitions. By default, it omits GC stack maps/spills only when at
most eight GC references are live. Higher-pressure calls keep the ordinary
placement: carrying references across call-clobbered registers can cost more
to allocate than the removed GC spill traffic. `Config` exposes safe A/B
controls, also available as `PROBE_NON_COLLECTING` and
`PROBE_NON_COLLECTING_MAX_LIVE` in the probes.

Debug builds bracket proven non-tail calls with a Store depth guard and
assert depth zero before `StoreOpaque::do_gc` traces or moves objects. Host
entry/exit restores the prior depth after normal completion, traps and caught
panics, including nested entries. Tail calls have no caller references live
across them and need no bracket. Release code emits no guard instructions.
The Store context has an additional fixed eight-byte field. The proof flag
uses existing padding in the 32-byte x64 VMFuncRef/VMFunctionImport layouts
(and costs four bytes in their 32-bit layouts). Transient frontend bitsets
are cleared per function and release capacities above the bound; retained
capacity is at most 16 KiB per compiler context. Analysis memory is released
after compilation; manifest metadata has the runtime's existing lifetime.

## Correctness evidence

* Graph tests reject direct/transitive allocation, unknown host imports,
  loops, recursion, grow and malformed definition annotations. An exponential
  acyclic call graph exceeds the transitive bound and is rejected.
* Linked tests use copying, mark-compact and generational collectors. A
  proven leaf links; allocating and host replacements (including InstancePre)
  do not. References survive calls and subsequent collection. A trap does not
  poison a reused Store's guard, and caller epoch interruption still works.
* Fault injection temporarily admitted struct allocation into the whitelist.
  With a deliberately small initial heap, all three collectors tripped the debug check
  before collection (`collection reached from a non-safepoint callee`, exit
  101). The injection was removed. This is a negative check of the guard,
  not a relaxation shipped in the analyzer.
* New JS regressions cover adapter identity/source/length, missing and wide
  arguments, apply/construct, closures and exceptions; all truthiness types,
  coercion side effects and single evaluation; and references surviving heavy
  allocation plus getter/proxy reentry. Existing unit tests cover cached
  reads, lazy mutation/invalidation, direct finalization-hook calls and WAT
  consumers. The complete library suite and both new GC JS variants also ran
  under each collector.
* The three vendored patches apply to pristine crates.io 50.0.0 sources and
  reproduce every recorded patched-file hash.

## Measurements

The final gate and measurement summary is below. Raw local evidence is in
`target/compile-calls/`; `examples/native_probe.rs` supplies per-function
compile times, callee/operator histograms and CLIF. `examples/call_run_probe.rs`
compiles outside the counter window, warms engine modules once, and measures
fresh-store guest execution through perf's acknowledged enable/disable FIFOs.
It bounds retained prepared stores at 16. Only trusted same-build serialized
artifacts may be supplied to its optional native-artifact argument.

Wall time and CPU time varied under the other lanes' host load. User-space
instruction counts are primary. Native sizes below mean serialized Wasmtime
artifacts, including code, metadata and alignment, not only `.text`. GC spill
counts identify the frontend's four-byte explicit GC slots and their address,
store and reload instructions in emitted CLIF. Compilation RSS is distinct
from the executing program's GC heap and from artifact serialization copies.

### Final release pair

Three warmed samples, median. Compilation CPU is process CPU, not elapsed time.
The final source compiler includes the merged interned/numeric-name work; this
lane alone changed the pre-name-merge source count from about 62.15 to 61.94
billion instructions. The common-translator table below isolates this lane's
emitted-code changes from the upstream exception-table cache-key fix.

| Metric | Original base | Final candidate | Change |
| --- | ---: | ---: | ---: |
| Offscript compile instructions | 62,151,672,088 | 53,439,795,739 | -14.02% |
| Offscript compile CPU (s) | 7.294 | 7.273 | -0.29% |
| Wasmtime compile instructions | 127,722,456,218 | 105,525,814,298 | -17.38% |
| Wasmtime compile CPU (s) | 10.984 | 9.067 | -17.45% |
| Wasm bytes | 12,639,865 | 11,851,248 | -6.24% |
| Native artifact bytes | 69,876,064 | 59,431,304 | -14.95% |
| Native .text bytes | 43,642,880 | 38,338,560 | -12.15% |
| CLIF instructions | 10,322,097 | 9,174,431 | -11.12% |
| GC spill stores | 309,474 | 212,909 | -31.20% |
| GC reloads | 949,698 | 818,264 | -13.84% |
| GC-slot address calculations | 1,268,266 | 1,040,243 | -17.98% |
| Stack-map calls | 511,719 | 396,953 | -22.43% |
| Stack-map roots | 2,625,426 | 2,163,960 | -17.58% |
| Compile peak RSS (MiB) | 723 | 604 | -16.46% |
| base.js guest instructions | 173,288,187 | 167,176,407 | -3.53% |

The counted final IR input is identical to the dumped input after normalizing
only the runtime namespace hash: all non-custom sections and the exact import
effect requirements match. The added entry-contract marker has no lowering
in supported configurations. This equivalence is recorded in the JSON.
Final compile RSS samples were 603–606 MiB; native CPU samples were 8.960–9.202 s.
A prior cold candidate invocation did 66.67 billion source instructions while
preparing new compiler-profile cache files; it is not mixed into the warmed
comparison. Source, native compilation, guest execution and CLIF dumping are
separate measurements. Dumping CLIF took several minutes and is excluded from
the compile timings.

### Stages with one translator

Same release translator, fuel off, epoch on, no inlining, quick opt-level none.
Intermediate CPU samples were noisy (10.97–16.05 s during concurrent rebuilds);
the release-pair repeats above supersede their CPU comparisons. Sizes include
both native code and serialization metadata. The `reads` experiment is rejected.

| Stage | Native compile instructions (B) | CPU (s) | Artifact bytes | .text bytes | CLIF | Spill stores | Reloads | base.js guest instructions |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| base | 119.654 | 12.682 | 69,913,312 | 43,642,880 | 10,322,097 | 309,474 | 949,698 | 173,288,187 |
| adapters | 105.943 | 10.969 | 60,694,944 | 38,100,992 | 9,310,912 | 236,846 | 861,558 | 173,272,023 |
| effects | 105.604 | 14.475 | 59,478,448 | 38,375,424 | 9,175,988 | 212,909 | 819,000 | 167,227,219 |
| booleans | 105.525 | 16.048 | 59,429,288 | 38,338,560 | 9,174,431 | 212,909 | 818,264 | 167,210,851 |
| reads (rejected) | 103.160 | 11.918 | 58,241,896 | 37,318,656 | 8,977,873 | 212,911 | 818,296 | 167,274,249 |

The common-translator retained path reduces native compile instructions from
119.65 to 105.52 billion (11.8%). Adapter sharing is the main gain. The
bounded non-collecting step saves another 0.32%, and boolean fusion 0.075%.
Non-collecting calls increase .text slightly through ordinary call-clobbered
register allocation, while reducing stack-map metadata and total artifact size.
An unrestricted spill-elision experiment raised native compilation by about
0.35%; the eight-live-reference limit retained the profitable subset. Limits
0/1/2/4/8/16/32/unlimited were compared on the same input. No purity or alias
facts were added to calls.

Earlier staged source samples (before later name merges and final allocation
cleanup) were: adapters 61.994 B / 9.744 CPU s; early effect analysis 62.914 B /
9.782 s; boolean fusion 62.331 B / 9.787 s; local reads 62.455 B / 7.586 s.
The early eager edge graph was replaced by the demand-driven bounded DFS.
These are historical samples, not claims about final source-compiler cost.

### Runtime checks and rejected cached-read localization

Quick-tier Zoo uses the same fixed-iteration drivers as the gate, with only
fresh-store guest execution counted. `effects off/on` recompiles the same unit
with the no-safepoint option disabled/enabled. `local reads` is the rejected
unit-local-helper experiment with effects enabled. Each count is a complete
fixed workload, not net instructions per benchmark iteration.

| Quick-tier workload | Effects off | Effects on | Change | Local reads change |
| --- | ---: | ---: | ---: | ---: |
| raytrace | 2,492,915,794 | 2,356,332,145 | -5.48% | +4.83% |
| richards | 1,758,190,802 | 1,706,116,723 | -2.96% | +12.93% |
| navier-stokes | 3,088,275,862 | 3,017,003,264 | -2.31% | +0.00% |
| deltablue | 2,207,574,053 | 2,100,567,203 | -4.85% | +10.98% |
| splay | 5,939,751,729 | 5,759,335,968 | -3.04% | +1.42% |
| crypto | 1,804,412,065 | 1,747,916,336 | -3.13% | +1.30% |

Named-only localization regressed Raytrace by 4.1% and Richards by 9.4%;
method-only regressed them by 0.8% and 3.6%. Both kinds are removed. The helper
bodies contain 70 and 204 Wasm operators; copying their complete guards at all
98,766 sites would add roughly 11.8 million operators before simplification,
versus 3.37 million in the unit. That is a cost estimate, not a measured inline
implementation. A future experiment could split a bounded non-collecting hit
probe from the allocating miss, or compile two local helper functions at the
runtime optimization level. Those require their own compile/runtime and size
measurements; this lane does not impose that architecture.

The release Zoo gate uses the shipping whole-module configuration. Its runtime
instruction results are below; this gate alone would not have caught the
quick-tier localization regression, because whole modules retain runtime bodies.

| Release Zoo | Reference instructions | Candidate instructions | Change |
| --- | ---: | ---: | ---: |
| raytrace | 1,762,638,636.5 | 1,739,648,227.0 | -1.30% |
| richards | 1,094,317,063.0 | 1,091,423,926.5 | -0.26% |
| navier-stokes | 2,276,549,213.0 | 2,270,473,524.0 | -0.27% |
| deltablue | 1,382,139,007.0 | 1,377,098,745.5 | -0.36% |
| splay | 1,124,993,444.0 | 1,113,883,318.0 | -0.99% |
| crypto | 1,320,694,394.5 | 1,306,350,803.5 | -1.09% |

### Final gates and remaining costs

* The exact requested `default,unoptimized` regression selection passes:
  582 JS variants; 277 library tests, 15 ignored; CLI 12, buffers 5, benchmark 4,
  retained 6, pipeline 9 and modules 20.
* Shipping and unoptimized Test262: sample 559/559 each; touched directories
  1,363/1,367 each. The four nonpassing sloppy tail-call variants already fail
  in `/data/ferro-agents/trunk-status.json`; there are no passing-to-failing
  variants. Shipping measurements are recorded with `test262-progress.py`.
* Copying, mark-compact and generational: effect/link/legacy-artifact tests,
  both allocation/reentry JS variants and linked shared-adapter source execution
  pass. Earlier full library runs also passed under each collector.
* `scripts/agents.py check --path .`, `git diff --check`, and vendored-patch
  reproduction/hash verification pass.
* Release Zoo comparison on CPUs 10,11 passes explicit 5% score, 15% compile
  and 2% size limits. Seven compile samples were used after noisy CPU outliers;
  the score setting remains `--repetitions 1`. A previous single-score run
  varied by about 10% despite equivalent code and lower instruction counts.

Calls above eight live references retain GC spills. Loops, recursion, unknown
operators, indirect calls and opaque imported work remain conservative. Cached
property hits still call the optimized runtime and remain safepoints because
their miss can allocate or enter JS. Whole-module named adapters remain for
WAT/finalization-hook compatibility; units share the seven shapes. JS Function
objects, source records and code-table positions retain their original identity.
The module proof flag adds one serialized byte per function and Rust metadata
padding; measured RSS includes that overhead. Table slots remain, while fewer
escaped adapter definitions need distinct funcrefs. The result does not claim
that GC allocation traffic or live JS heap size decreased.

All raw counts, repeat samples, runtime A/B variants, gate output and the
input-equivalence evidence are in `compile-calls-measurements.json`. Local
logs and dumped CLIF are in `target/compile-calls/`. The rejected local-read
experiment was measured from the archived experimental binaries, before it
was removed from the shipping commit series.
