# Store-local runtime import resolution experiment

Base: `0e7cc69ab19f470cf822ce0d8b55891ea68bcc25`, separate worktree
`/data/ferro-agents/agents/lazy-warm-imports-20261101`. Originals and the
investigation branch are unchanged. This is a bounded prototype for a paired
measurement, not a demonstrated performance improvement or default change.

The investigation attributes 4.611 M instructions / 0.448 ms to resolving
imports across twelve large-fixture batches. That is the gross ceiling for
this path, not an expected saving. Wasmtime already caches export handles;
its ImportType also retains borrowed names/raw types and constructs public
types only on `ty()`. The existing loop calls no `ty()`, so there is no type
construction to remove. The remaining repeated work includes name-to-atom and
atom-to-export lookup, fetching/converting the existing export, and a temporary
argument-vector allocation per unit.

The experiment retains successfully resolved runtime exports in `State`, keyed
by their exact names, then reuses them in later units. These are handles to
stable functions/globals/memories/tables/tags, not snapshots of mutable values.
First use adds a host lookup, name copy and map insertion; subsequent hits skip
Wasmtime name resolution. A single-batch program may lose, and repeated overlap
must be measured before retaining this design. No work is moved to an unmeasured
setup or a global/module cache.

The cache is tied to the actual runtime Instance in one Store. State replacement
drops it; another runtime/no matching State takes the original lookup route.
It admits at most the lesser of the runtime's actual export count and 1,024
names, with at most 64 KiB copied key bytes. Once either limit is reached,
ordinary lookup remains the correct fallback. HashMap bucket capacity and
allocator overhead are additional retained memory; name bytes alone are not
the total. No runtime exports are eagerly enumerated/materialized to seed it.

The import vector is reused only up to 1,024 elements. A module can duplicate an
import arbitrarily many times, so larger temporary capacity is dropped after
use rather than retained as a store-wide peak. The context returns to State
before `Instance::new`; its argument vector remains an owned local across
instantiation. Nested use has independent live storage. Returning an outer
vector preserves the larger bounded nested scratch buffer and never overwrites
the nested export map. Both lookup errors and instantiation errors release or
recycle bounded scratch. Wasmtime's safe `Instance::new` still validates import
count, engine/store ownership and all function/global/memory/table/tag types.

With `FERROSCRIPT_TIMINGS=1`, each resolution prints total imports, cache hits,
ordinary resolutions, retained map entries/capacity, key bytes, vector capacity
and Extern size. This is for the per-batch overlap/retention census; normal
measurements must disable diagnostics. The diagnostic counts do not establish
CPU/RSS savings. Real small/large bundle counts, first-use costs, normal process
instructions and actual HWM remain the benchmark coordinator's pending work.

Validation at this prototype:

- Three focused host tests pass. They cover mutable-global identity, wrong
  import types/missing exports, another runtime, live outer/nested vectors,
  1,025 duplicate and unique imports, key-byte limits and correct fallback.
- The new JS fixture passes whole-module default/unoptimized checks and an
  explicit dynamic/eager versus real-lazy unit comparison under both options.
  It exercises shared global state, several helper families, nested Function
  construction, regex and rejected dynamic syntax followed by successful use.
- The existing module-record test covering namespaces, top-level await,
  dynamic import and import.meta passes.

Exact wrapper commands/logs and source hashes are retained under
`/data/ferro-agents/lazy-warm-fix-20261101/imports/`. No Test262 or release
performance gate is claimed here. The root integrator owns the small/large
release A/B, cold/first-use tradeoff, combined conformance and merge decision.
