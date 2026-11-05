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
