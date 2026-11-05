# Tier-0 cold-load costs

This lane starts from integration `ed5b51ca`. It leaves bytecode coverage, Scope
storage and fallback granularity to the other lanes. Tiering remains opt-in.
Measurements and the checkpoint receipt are appended to `tiered-execution.md`.

The original accounting put 40.612 G instructions in Full Wasmtime compilation,
17.291 G in the Rust frontend beyond parsing/bytecode, 3.559 G in Boa, 0.950 G
in Oxc/bytecode, and 4.068 G in an unexplained residual. The interpreter's entire
load execution was 0.241 G instructions. The expected benefit of this work is
less compilation and metadata for thousands of small native helpers; dispatch
optimization cannot close the cold-load gap.

## Measurement boundaries

`bench/tier0/load-cost.py` now seeds only the shared runtime and copies that seed
into a new cache for every sample. Previously its seed executed the whole input,
which warmed the independently cached RegExp and Intl engines. Subtracting those
warm execution windows from a CLI cold load incorrectly left their compilation
in the residual. There was also an allocator mismatch: the CLI uses the native
jemalloc allocator, while the old example used the system allocator. The probe
now installs the same allocator and configuration as the CLI. The matched
pre-change frontend is 20.627 G instructions and the initial Full compile
39.561 G, versus 21.800 / 40.614 G with the system allocator. RegExp and Intl
compilation cost 2.421 / 3.852 G; subtracting them leaves 0.229 G for load
execution. These configuration differences explain the historical residual;
changing the probe is not a shipping runtime speedup.

The probe has independent engine-compile windows, a total window, and an
optional CLI host mode to include ordinary cache publication.
Nested instruction windows must be subtracted, not added to their parent.

`--config bowser` selects the quick compiler explicitly: opt-level none,
backtracking register allocation, no inlining, epochs and no fuel. It follows
`examples/native_probe.rs`, including its stack and initial heap settings.
It changes the initial unit's compilation, while tier-0 promotions retain the
existing Full policy. This measures that host configuration without modifying
Bowser or changing the CLI's default bootstrap policy.

## Sharing native creation sequences

Native helper code has no JavaScript identity. Each call still allocates its
own Function, borrows the same Scope and receives the original `this` and
arguments. After binding and source-descriptor resolution, identical straight
line helpers can share code, with differing i32 immediates stored in immutable
site records. Instructions, types, locals and all other operands must match.
Helpers reading constructor metadata, declaration islands, control flow and
unmatched code retain their general implementation. Named-property cache operations
also stay private to their original site: their cells assume a fixed key, which
must not become a varying record load.

A record contains the code-table index and varying words. Bit 31 of a closure
opcode's operand identifies a record; ordinary operands retain their code-index
meaning. The otherwise unused fourth helper argument carries its record address
as an i31. Names, descriptor addresses, private binding keys and flags are loaded
from the record rather than conflated across sites. The existing helper ABI and
closure factory preserve closure/prototype identity, source text, mutable
captures, arity and inferred names.

After table lowering assigns initial-unit code indices, patch cells can be
serialized into the bytecode and records. The unit linker already checks its
fixed table base. The optimized ABI therefore needs no large native function
containing thousands of initialization stores. The unoptimized funcref ABI
retains its runtime holder initialization.

All shape keys, grouping maps and patch vectors are compilation-local. Records
have exactly one script-unit lifetime and add no GC roots or per-call objects.
Sharing occurs after native lowering and body passes: those passes still visit
the temporary helpers. This is a remaining frontend cost, not a claimed saving.

## Boa boundary

Deferring Boa is not a switch in the current structure. Its complete AST still
drives lazy selection, early errors, static-name ordering, native island lowering,
function-source descriptors and closure creation metadata. Scope analysis feeds
native lowering and binding resolution. Removing it for interpreted functions
requires producing that metadata directly from Oxc and parsing only native
ranges with equivalent early-error and lexical-context checks. Replacing a Boa
body with empty text would lose both checks and captured-name information.
This lane does not make that incompatible substitution.

## Cache-cell placement

The translated-function list outlived 14,500 deleted lazy stubs. A failed
`WatModule::get_function_key` lookup deliberately scans every function to
preserve compatibility with in-place renames. Repeating that scan for obsolete
names made cache-cell placement quadratic in removed names times remaining
functions. In the matched helper-only checkpoint this was 4.218 G instructions /
0.481 s.

A compilation-local set of actual defined names rejects missing names before
lookup. Present names still use the original lookup and its alias/rename rules;
iteration and cell-allocation order are unchanged. The set is bounded by the
unit's function count and released at the end of placement. The diagnostic
`FERROSCRIPT_PROFILE_LINEAR_READ_SITES=1` retains the old scan for an isolated
same-binary comparison. It must produce exactly the same Wasm, and is not part
of cache identity because it changes only lookup work.

## Pre-integration helper checkpoint

Release-configured wrapper builds, CPU 10, one compiler thread, three fresh
processes per inclusive phase window, matching native allocators. The source
baseline is integration `ed5b51ca` plus measurement instrumentation. The helper
checkpoint is `9a9062f6`; it precedes the suspension integration.

| Component | Before, G instructions | Shared helpers/code cells, G instructions |
| --- | ---: | ---: |
| Whole embedding load window | 66.739 | 61.849 |
| Rust frontend | 20.627 | 19.767 |
| Initial Full Wasmtime compile | 39.561 | 35.548 |

Whole-window median seconds are 6.577 / 6.020. The instruction saving is 7.33%;
initial Wasmtime work falls 10.14%. This combines helper sharing and serialization
of code-index cells; it does not claim separate instruction savings for those
two parts. Final integrated measurements include incoming suspension support
from `409f0490` and must not be credited entirely to this lane.

## Final integrated checkpoint

Final code `6a473a2c` includes integration `409f0490`. The final cache-key guard
keeps property-cache operations out of generic sharing; a regression alternates
keys on the same shape. Page and all six Zoo unit Wasm outputs are byte-identical
before/after that guard, and the principal cold windows were repeated afterwards.

The final CLI median is **34,995,556,398 instructions / 3.564 s**. The Bowser
quick-host window is **29,868,113,522 / 2.988 s**. The two-second target is still
unmet. Source functions compiled through load are 765 native initially plus one
tier-up, **766 total**; combined compiled machine bodies are 2,796 plus 8. Full
native body bytes through load are **4,110,526**; Bowser-host quick initial plus
Full hot code is **4,615,993**. Creation sites now use two native helper bodies,
while 1,667 expression islands still cost 1,656,614 Full native bytes.

The same-binary lookup control costs 2.108 G instructions in cell placement,
versus 0.077 G with filtering; whole frontend work falls by 2.032 G. This is an
isolated comparison on the merged graph, unlike the incoming suspension savings.

Final library tests pass 308/308 (16 ignored); full linked JS passes 672 cases in
both variants at each of infinity and 2. The targeted Test262 selection passes
2,536/2,536 across 1,470 files at off, 0, infinity and 2, and the unoptimized
infinity diagnostic has the identical passing set. Ordinary JS passed 672 cases;
the expanded fixture was rerun separately in both whole-module variants. Zoo's
worst instruction increase is Richards +4.4085%, within the fixed 5% gate.
Default outputs match the merged integration receipt exactly, so the release
perf gate is waived under the user's byte-identity rule.

Remaining work is eager Boa, native island state/contexts, temporary helpers and
stubs still visited by body passes, and constructor/selection support owned by
other lanes. Fixed RegExp/Intl compile work is about 6.24 G instructions; caching
precompiled fixed engine assets with the runtime could avoid repeat first-use
compilation, but their one-time work and memory must remain accounted for.
The full expanded Test262 matrix/samples remain deferred under the checkpoint
rule. The receipt and complete breakdown are linked from `tiered-execution.md`.

## Integration handoff boundary

The final reference check found that `agent/tier0-phase1` advanced to `363b49c2`
(class-context integration) after these gates. This checkpoint deliberately
records the tested `409f0490` integration snapshot; its numbers do not describe
the newer class-context merge. The next checkpoint must merge `363b49c2` (or the
then-current integration head) and repeat the relevant combined gates. This
preserves a reviewable checkpoint under the user's short-session rule rather
than attaching unmeasured code to the report.

## Combined class-context checkpoint

Merge `7f561915` incorporates `agent/tier0-phase1` at `363b49c2` into the
previous `4dfe215d` checkpoint. Both source-descriptor paths are retained: the
optimized shared-factory path checks initializer descriptor bounds, while the
generic ABI keeps stable constructor ids without sharing unindexed stubs.
Creation sharing and missing-name filtering remain enabled. The combined
positive-tier cache family is `tier0-classes-context-creators-v32`.

The merge's cold Full CLI result is **26,339,704,781 instructions / 2.775 s**;
the Bowser quick-host total window is **22,553,685,371 / 2.399 s**. These are
three-process medians with the same runtime-only seed, CPU 10 and single compiler
thread as the preceding checkpoint, not a Bowser application measurement.
The two-second target remains open. The merged Rust frontend costs 9.139 G
instructions, initial Full native compilation 10.627 G and Boa syntax/scopes
3.457 G inside that frontend. Incoming class-context improvements account for
part of the combined saving; it is not credited entirely to this lane.

Both-variant linked JS passes 674 cases at infinity and 2. Infinity has
4,804,446 interpreter entries and zero compilations; threshold 2 has 6,421
entries and 3,037 compilations. Both unoptimized and shipping targeted Test262
at 2 pass 2,536/2,536, with the preceding checkpoint's off passing-set hash.
Seven default-off Wasm outputs remain byte-identical to the gated integration
receipt, so the user's release-perf waiver applies. All six Zoo instruction
comparisons pass, worst Richards +4.40835%. The full threshold matrix and
stratified sample remain deferred under the lighter checkpoint rule.

The actual load initially compiles 511 of 15,451 base.js source functions;
14,940 interpret and one source function tiers up, making 512 compiled through
load. Initial combined native bodies are 2,353,344 bytes across 2,992 machine
bodies; the hot unit adds 3,792 bytes across eight. The remaining 1,669 expression
islands cost 1,647,555 native bytes. Creation sharing removes 7,102 helpers;
7,104 site records occupy 85,248 data bytes, leaving 491 creation helper bodies
and 83,426 native bytes. The remaining derived/selection contexts are owned by
the class lane. This checkpoint leaves their implementation unchanged.

`FERROSCRIPT_TIER_CENSUS` now includes helper ownership and construct kinds.
Join it with native-census output using `bench/tier0/helper-census.py`; names
identify actual retained machine bodies, while removed helpers remain site
counts. `PROBE_HELPER_COUNTS=PATH` on the load-cost example injects four i64
global operations per initial-unit island entry and writes invocation counts.
The counter module is never published to production caches. Use an uninstrumented
artifact for native footprint and timing claims. Counters add eight bytes per
instrumented island for that diagnostic Store and no per-entry allocation or
host crossing; normal compilation and the default probe do not add counters.

Exact counters enter all 1,199 class islands at load: 1,339,233 native bytes,
81.3% of the island footprint. First-use deferral leaves this dominant work on
the load path. Only 292 islands / 283,057 bytes never enter (17.2% gross bytes),
mostly 61 native for-in helpers / 244,962 bytes. That is an upper bound before
lazy-thunk costs, not a measured latency saving. Standalone RegExp islands are
242 bodies / 32,835 bytes, so a regex state-table rewrite is a low priority.

The next sharing experiment must preserve the fourth argument of declaration
islands: it carries the initialization Scope, unlike the record-capable leaf
creation ABI. Consider an explicit extra record operand or a guarded runtime
recipe, retaining per-site property-cache cells and per-evaluation identity.
Simply widening the current sharing filter would corrupt metadata. All classes
executing also means eager Boa (3.460 G) and the fixed engine compiles (6.235 G)
remain real follow-up costs. Provisioning native engine assets must account for
work at provisioning rather than silently removing it from the cold gate.
No new production optimization is claimed beyond the integration merge.

The combined receipt is `benchmarks/tier0-load-costs-merged-2026-11-05.json`.
Optional counter instrumentation passes four exact-output fixture runs at
infinity/2 and leaves uninstrumented unit Wasm byte-identical. Sampling was
unavailable under host perf-event permissions; phase instruction windows remain
the evidence. At handoff integration has advanced to `03b353d1`, after freezing
this checkpoint on the requested `363b49c2`. Per the short-session rule, merge
that new head first next session; its changes are not attached to these results.

## Third-session class-method records

The merge guard excludes derived-context creators and field hooks from tagged
record sharing: their call sites require plain code indices. The merge initially
trapped four existing class scripts at infinity; the targeted infinity and 2
reruns pass both compiler variants after guarding contextual helpers.

The next path outlines exact native sequences for ordinary named class methods
into `fs_tier0_class_methods`. One immutable record contains a count followed by
12-byte `(name key, strict flags, source descriptor)` rows. Each run passes the
original Scope and target to the precompiled runtime; the class-binding helper
keeps its fourth initialization-Scope argument unchanged. The loop calls exactly
the existing closure factory, nonconstructibility marker and method-definition
helper in source order. Every method remains a fresh Function with its own source,
name, arity, Scope, home object and property state. No argument/frame wrapper,
per-entry metadata object, new GC root or host crossing is added.

Computed names, accessors, private elements and any nonmatching sequence retain
the native path. Runs end at intervening instructions or a changed target, so
static/instance targets, duplicate definitions and evaluation order are preserved.
Unoptimized units retain their existing factories and therefore do not match this
fast path. The pattern scan and records are bounded by native class helper size;
records transfer directly into unit data and live with that unit. Output buffers
are allocated only for helpers with a matching sequence, and each record reserves
its exact size. Native lowering/body passes still visit the original sequences
before this late outlining step. Cold instruction savings require release
measurement; a smaller method loop alone does not establish lower RSS.

Synthetic constructor sharing follows method outlining. The translator records
only implicit constructor names in initial positive-tier units, then the late
pass compares complete parameters/results/locals/body structure after source
resolution. Equal code is referenced through one definition; immutable source
records and each Function object's Scope/name/prototype/identity remain separate.
Constructor metadata still supplies the actual constructor/new.target, so changing
its heritage or using Reflect.construct cannot bind it to the representative.
Nonmatching field/private/native contexts keep their full bodies. This adds one
compile-local Vec (24 bytes in WasmTranslator), not a Program/Function field or
Store cache, and avoids collecting it in hot-body compilation. Shape maps and
reference replacements die after the pass. Earlier lowering/body passes still
process all synthetic constructors; this primarily avoids repeated Wasmtime work.


## Third-session checkpoint outcome

Source `229d914d` merges integration `03b353d1`. Immediate combined Full CLI /
quick-host medians are 23.160 G / 2.533 s and 19.979 G / 2.153 s; the corrected
recipes/constructors checkpoint reaches **21.348 G / 2.336 s** and **18.430 G /
2.033 s**. Both targets remain above two seconds. The merge's contextual-creator
traps were fixed before final gates. The cold bundle saves 7.83% / 7.75% instructions;
its changes are not attributed independently by feature.

All 15,451 base.js source functions start interpreted, with one source tier-up.
Combined initial/hot native bodies occupy 1,358,733 bytes (25.08% below the
immediate merge), including two shared implicit constructors / 662 bytes instead
of 250 / 109,328. Named-method outlining replaces 6,468 static creation sequences
with 1,070 records / 81,896 bytes. Class islands remain 1,199 bodies / 908,396 bytes,
and all enter during load. The shared runtime adds 641 body bytes but keeps the
same 8,384,512-byte text segment. Unit data grows 75,848 bytes; full code/data/
serialized footprints are separated in tiered-execution.md. No peak-RSS reduction
is measured: final tiered peaks are 351.4–366.6 MiB. Temporary IR/capacity and eager
Boa still dominate compiler memory; no steady guest-heap measurement is claimed.

Full linked JS passes 680 cases at infinity and 2 in both compiler variants; four
new cases pass at 0 and in ordinary whole-module variants. The expanded Test262
selection has 19,337 / 19,365 identical passing variants at optimized off/2 and
unoptimized 2. Its 28 nonpassing variants belong to the same 14 known class paths.
Seven default-off outputs are byte-identical, invoking the user's release-perf
waiver; Zoo's worst instruction delta is Richards +4.4081%. The full expanded
threshold matrix/samples remain deferred under the lighter rule.

Boa syntax/scopes still cost 3.4565 G; their metadata/validation contracts remain
required. Full RegExp/Intl first-use compilation costs 6.2356 G (quick-host 4.7215 G).
A two-Store / one-Engine check confirms four engine loads but only two compiles:
code is cached per Engine and on disk; per-page instantiation remains. Neither
fixed compilation is silently excluded from the cold gate. See the final section
of tiered-execution.md and its tier0-load-costs-recipes-2026-11-05.json receipt for
measurements, provenance, remaining costs and the checkpoint boundary.

## Fourth-session shared-runtime gate and class-shape experiment

The shared-runtime definition now explicitly includes the fixed lazy engines.
A fresh source-cold Full CLI load measures **15.111 G instructions / 1.836 s**;
the quick-host probe measures **13.708 G / 1.614 s**. The old engine-cold numbers
remain **21.348 G / 2.336 s** and **18.430 G / 2.033 s**, respectively. All use
CPU 10, one compiler thread and three independent processes. The harness adds
`--shared-engines` without changing its previous default. Its warm script touches
all four fixed modules; only compatible `runtime-*` artifacts seed each fresh
cache. No source-specific program cache is seeded. See the shared-runtime receipt
linked from `tiered-execution.md` for the exact protocol and phase medians.

The class experiment retains every site's original generic frame ABI. Equal
native setup shapes call one five-argument recipe; the extra i32 points at that
site's immutable varying constants. A per-site tail-call thunk passes the
original Scope, this, arguments and metadata unchanged. In particular, declaration
initialization still receives its original fourth Scope argument, and reentry
cannot replace a process-global record pointer because there is no such pointer.
No JavaScript wrapper or argument array is introduced. A private typed code
reference per recipe lives with its unit/Store and refers only to native code.
The sites tail-call through that reference because Full Wasmtime inlines direct
calls back into each site, defeating the code sharing. Every
constructor, prototype and method is still created by the original runtime calls
in the original order. Source descriptors, method-run addresses and binding keys
remain site data. Mutations, aliasing and identity therefore stay per evaluation.

Shape matching includes complete parameters, results, locals, all nonvarying
instructions and recursive If structure. It rejects raw instruction text except
the exact Scope prologue, named branches/loops/EH, contextual islands and late
named-property-cache operations. NaN immediates stay native because Debug does
not distinguish their payloads. General fallback retains every other class shape.
Grouping, shape keys and constants are compilation-local; only exact varying
word records survive with the unit. The added native thunks and shared recipe
bodies must both count in the native census. Smaller bodies alone do not prove
lower resident memory; AST/native lowering/body-pass work still happens first.

### Boa deferral contracts and staged implementation boundary

The remaining **3.458 G** Boa cost is not a cache miss: every new source unit
still builds and analyzes its complete Boa AST after Oxc has already parsed,
analyzed and emitted bytecode. `compile_unit` then uses Boa for capability checks,
source-bound lazy selection, canonical-name ordering and native translation.
`lazy::Select::consider` obtains free/static names from the original AST, and
`jawsm::translate_lazy_stub` may still reject an interpreted candidate because
of a surrounding lexical/class/eval context. `translate_tier0_children` visits
Boa-owned class/regexp/iteration islands even when the owner is interpreted.
Dropping bodies before those decisions loses contracts that hot promotion also
requires. Caching the complete AST would retain its graph and would not help
the first source-cold visit.

The supported next step is compact, source-bound per-function summaries from
the existing Oxc semantic lifetime: exact source/body ranges, parameters and
strictness, free references/captures, static names, declaration kinds and lexical/
private context. A leaf with no creation or native island requests can use that
summary first. Native fallback must parse the original range with its lexical
context before lowering, and promotion must reuse the established Scope layout.
The enclosing script must still validate every early error before executing,
including errors in bodies that never run. The Oxc summary must therefore be
checked against Boa's current validation and capture contracts before becoming
the authority. The summary must not retain an Oxc arena or a second source copy;
its ownership should match Program/Script records and existing bounded caches.
No production Boa parse/scope skipping is claimed by the shared-runtime cache
measurement or by class-code sharing.

## Fourth-session final receipt

Source `75c4f50e` merges integration `abb72232` (`f20f5297`). Direct recipe tail
calls were rejected: Full Wasmtime duplicated the recipe at every site, growing
native bodies by 10,374 bytes. Typed code references preserve sharing in both
native tiers. The guarded path converts 234 of 1,199 class sites into 234 thunks
and ten shared bodies. Class native bytes fall **908,396 -> 839,108**; combined
initial/hot bodies fall **1,358,733 -> 1,289,445**. The 965 general class bodies
still occupy 813,515 bytes. The records add 4,484 data bytes; initial linear
reservation stays 163 pages. Ten global cells/function-reference definitions add
160/320 host bytes, plus unmeasured associated metadata/capacity. No guest heap
or peak-RSS improvement is claimed.

Full/quick embedding instructions are **14.817 G / 13.574 G**. After all own gates
finish, three alternating baseline/candidate Full CLI processes measure
**15.114 G / 1.836 s** versus **14.860 G / 1.820 s**; the serial quick probe is
**13.574 G / 1.620 s**. Both pass the two-second shared-runtime definition. The
original shared-runtime baseline also passes (15.111 G / 1.836 s CLI, 13.708 G /
1.614 s quick). The historical engines-cold controls remain above two seconds.
Concurrent gate-time wall samples are retained separately as noisy repeats.

Linked JS passes 688 cases in both variants at infinity/2; the new fixture passes
both variants at 0 and all eight selected whole-module cases pass. Shipping
off/2 each have exactly 19,337 / 19,365 passing Test262 variants, with the same
passing set as the previous receipt; unoptimized methods pass 627/627. Default-off
minimal/Zoo Wasm hashes match; the release gate uses the user's waiver. Zoo's
worst warmed instruction delta is Richards +4.4084%, with zero timed entries or
compilations. The full threshold matrix/sample remain deferred by the lighter
checkpoint rule. See the final section of tiered-execution.md and
`benchmarks/tier0-load-costs-code-roots-2026-11-05.json` for the complete receipt.

**Remaining:** Boa syntax/scopes still cost 3.457 G and no lazy Boa parsing is
implemented. The contracts above are the starting point for the next session.
Sharing more class shapes requires preserving named control-flow targets and
other per-site metadata through the general fallback; the remaining class bodies
and 257,164 bytes of native for-in islands remain the largest native census costs.
