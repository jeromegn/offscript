# Global records in deferred bodies (8171d719 checkpoint)

This describes the initial all-name checkpoint. The current deferred policy is
narrowed to loop-read names in Full-selected batches; Quick reads and all
deferred assignments remain generic. See
[Deferred loop readers](lazy-loop-records.md) for that policy and its evidence.

Deferred compilation now applies the same `global_records` pass as eager
program units. Previously `compile_lazy_unit` stopped after table lowering and
went directly to function splitting; `finish_unit` also replaced proven global
reads and assignment references with per-name record helpers. In repeated
application work this left lazy bodies calling `fs_global_get` even after their
code was installed and every native cache request hit.

The pass runs after all recognition of the original global-read shape, including
scalar/direct-call lowering, and before splitting, cleanup and landing pads.
It is enabled only when the runtime manifest offers the existing record helper,
epoch and global scope. Compiler tier defaults and eager compilation are unchanged.

## Cost and lifetime

A hot global read can reuse its property's record after checking the runtime
epoch and accessor state. This avoids the generic global-cache lookup and its
runtime call. Existing eager documentation estimates approximately 90 instructions
for a generic hit versus 29 for an inlined record hit; that is a mechanism estimate,
not a measured saving for quick-compiled lazy bodies. The quick backend may retain
the local helper call. The Acorn workload also verifies its AST and tokens, so a
whole-workload gain must not be described as parser-only throughput.

Each rewritten canonical name adds one nullable Property global and one i32 epoch
global per batch instance, one reader, and up to three additional helpers for
assignment references. Reads of the same name in that batch share them. There is
no per-read allocation, new host crossing, name materialization or data copy.
Metadata and code scale with distinct rewritten names, and live roots with the
loaded batch instances. A cached Property can remain rooted after invalidation
until the next access or instance teardown, exactly as in eager units. This is
bounded retention, not a claim of zero memory cost. Cold compilation, native code
size and resident memory still require release measurement.

## Correctness and cache identity

The reused helpers retain the existing epoch, accessor, attribute and resolved
assignment-reference checks. Global property replacement, deletion, prototype
exposure and lexical predeclaration invalidate the runtime epoch. A global lexical
name absent from a deferred translator's exclusion set yields a null record and
uses the ordinary runtime path, including TDZ and immutable-binding errors.
The optimization does not change when an assignment resolves its reference or
evaluates its right-hand side.

Record globals are local to each Wasm instance, never imported from the runtime
or another batch. Names were already resolved and tracked during translation;
the late pass only reuses their canonical integer keys. It adds no names or data,
and the native dependency collector still runs after emission. Native lookup
continues to validate those dependencies and every existing exact state guard.

`Cache::new` includes `unit_tokens`, whose build token binds the executable path,
size, modification time, device and inode. A newly built candidate therefore has
a fresh cache namespace without changing a cache format or protected pin. Old
artifacts must not be renamed into that namespace for testing.

## Validation

The focused emitted-body regression checks that the actual mutation fixture has
Math, property and lexical-shadow readers and a shadow writer, instance-local
record globals, and tracked inherited canonical dependencies. This prevents a
fixture with direct eval from silently bypassing global-name proof.

The semantic regression exercises six reader, writer, attribute, RHS-mutation,
lexical and prototype fixtures with real deferred bodies. Each configuration runs
cold and twice from native batch caches in independent Stores; replay requires
native hits and zero translations. A later script checks lexical TDZ and shadowing
against already-populated record helpers. Eval runs separately so it cannot make
the original fixture's optimized-read coverage vacuous.

Focused checks passed: two integrated library tests (including 36 cold/native
Store visits), 16 JavaScript cases across default and unoptimized configurations,
and the existing cross-realm scripts/constructors test with forced lazy selection.
The realm run deferred 12 functions and compiled two actual lazy batches.
`scripts/agents.py check --path .` and `git diff --check` also passed. An initial
test-controller invocation misplaced the filter and was stopped; its retained
partial broad log is excluded from these results.

Release performance results are pending; no measured benefit is claimed here.
