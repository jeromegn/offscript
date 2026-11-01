# Direct-call hints from inherited canonical names

Deferred and dynamic units reuse canonical names placed by the initial program.
The direct-call pass previously searched only `module.data`, so a named scalar
body could be present in the batch while its name was absent from the pass's
candidate map. Calls through that name kept the general scalar dispatcher.

`call_protocol::direct_targets` now also resolves unique marked scalar-body
names through `data_offset_of` when the unit has shared name maps. This uses the
same local-before-shared precedence as normal name placement. The original
local-segment scan remains, including its aliases. No additional name text is
placed in guest memory.

This is a hint about the value a call might reach. The existing generated
`fs_direct_target` guard still checks the actual callee's code index, PLAIN
flag, realm and strictness. The direct call uses that Function's actual captured
scope. Every mismatch takes the original call path. Callee/receiver/argument
evaluation order and temporaries are unchanged. No target can be introduced
without both its marked body and scalar entry in the current module; this does
not specialize a body from a different deferred batch.

The additional compiler work is one canonical-map probe per unique named
candidate, using bytes the existing pass already encoded. Successful probes
remain in the native-cache dependency tracker. This can conservatively add a
positive dependency even when no callsite consumes the hint, bounded by the
number of unique named candidates in that batch. It may add guard work or safe
cache misses; no dependency is discarded. Candidate maps remain temporary
compiler state. The generated direct path creates no new Function, wrapper,
argument array, host crossing or retained cache. Dynamic mismatches pay the
existing direct-target check before taking the general fallback.

The emitted-Wasm regression uses exactly two functions in one batch. Its callee
name is supplied only by the inherited canonical map and is absent from the
unit's emitted name segments. With scalar lowering, the unit imports the direct
target guard; without scalar lowering it does not. The inherited name remains a
positive dependency. Additional tests cover ambiguous and unmarked candidates,
canonical-layer precedence, local aliases, mutation/restoration, strict/sloppy
receivers, bound/Proxy/non-callable replacement, exceptions, callee-before-
argument evaluation, a getter which rebinds the callee, and two closures with
the same code but different captured scopes. Runtime comparisons include eager
and lazy programs, scalar on/off, and the unindexed fallback.

This fixes a concrete recurring dispatcher cost; its measured benefit remains
open. A static census of the frozen Acorn workload shows that major identifier
helpers are not scalar candidates and many helper calls cross batch boundaries.
This change does not establish a material Acorn improvement. The existing
`FERROSCRIPT_QUICK_COMPILER=speed` experiment remains separate: optimized quick
bodies without module-wide inlining. No tier or compiler default changes here.
