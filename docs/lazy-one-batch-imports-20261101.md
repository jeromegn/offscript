# First import-cache population for a single lazy batch

This change defers the outer runtime-export name cache on the first resolution
only when the matching managed runtime has a validated lazy Program with exactly
one batch. The existing `RuntimeImports.runtime` marker records that attempt.
Second and later resolutions use the ordinary bounded cache, including eval,
Function construction and reentrant Wasm startup. Programs with zero or multiple
batches, unknown Programs and other runtimes retain their existing paths. A cache
that has already seen this runtime is never disabled.

The resolution still obtains every live Wasmtime export handle, builds the
ordered argument vector and calls safe `Instance::new` with full import type and
ownership checks. RuntimeImports returns to State before guest startup can
reenter; outer argument handles stay live separately. Failed lookup attempts also
restore the runtime marker and recycle bounded scratch. Cached globals remain
handles to mutable state, not copied values.

No field, public API, descriptor/native format, source identity, flag or extra
preparation step is added. The name cache retains its 1,024-entry/64-KiB key limits
when it starts populating; scratch retention remains at most 1,024 Externs. State,
Program and code lifetimes do not change. For a single resolution, the otherwise
unused map buckets and boxed name strings need not be allocated or retained.
Wasmtime's own export handles and the reusable argument Vec still occupy memory.
Requested bytes are not allocator-rounded memory or RSS.

The offline census under
`/data/ferro-agents/lazy-parity-20261101/import-cache-design-v1/` found 145 unique
imports/3,339 UTF-8 name bytes in the shipped Quick Network batch, and 240 unique
imports/6,245 bytes in bounded Full Acorn. No inspected generated batch duplicated
an import name. These count the removable Box copies, insertions and corresponding
outer-map lookup/clone work; full Wasmtime name resolution remains mandatory.
Base's twelve requested batches share 559 distinct names over 3,251 imports, so
its useful cross-batch cache remains unchanged. The prior 328,925-instruction
Network import phase includes much more than map population and is not an
achievable-savings estimate. Performance and resident-memory effects are unmeasured.

A future unit after a one-batch program repeats ordinary export lookups once as
it populates the cache. An arbitrary first module with many duplicate imports can
also repeat name lookup within that resolution. Both cases preserve semantics
but can trade performance against avoiding first-use map preparation. This is not
a claim that one-batch programs never execute dynamic source. No workload names or
source signatures determine the predicate.

Validation includes real compiler-produced zero/one/multiple-batch Programs;
first success, missing export and type mismatch followed by valid cached loads;
duplicate function identity and live global mutation; another runtime; actual
Wasm-start callback reentry; cache/scratch/name bounds under both population
policies; and cold/true native-cache replay in fresh Stores followed by Function,
eval, reflection, capture and mutation checks under both JavaScript configurations.
All six selected `runtime_import_context` library tests passed, followed by the
existing runtime-import-resolution JavaScript fixture in both default and
unoptimized configurations (2/2). The agent source guard and `git diff --check`
also passed. Exact terminal logs are retained in the lane's external
`one-batch-imports` evidence directory. Normal release measurements, total first
and follow-on instruction costs, Test262 and shipping acceptance remain separate.
