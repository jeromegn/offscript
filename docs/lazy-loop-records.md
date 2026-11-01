# Deferred loop readers

Full-selected deferred batches create global-record readers only for canonical
names read inside structured Wasm loops. Quick batches keep the shipped generic
read path and skip the selection/census work. All reads of a selected name in a Full batch share
the reader; other names keep `fs_global_get`. Assignment-reference resolution,
reads and writes remain on their existing runtime paths. Eager compilation keeps
its unrestricted `global_records::run` behavior.

## Tier scope and total-cost tradeoff

The pass requires `program.full_tier()` as well as the existing manifest offer.
That is the same stored coalesced-selection OR explicit Full override used by
native compilation and cache identity. It is not a new tier/default selector:
bounded coalesced programs and explicit Full requests retain the previous pass,
while Quick requests retain generic reads. A host's lack of a Quick backend does
not itself change this requested-tier policy. No benchmark or source names enter
the condition, and there is no new preparation, state, cache or per-call work.

The frozen 0dea controls emitted 69 readers/138 globals/4,770 reader-body bytes
for Base and 4/8/262 for Network under either lazy policy. Acorn emitted 4/8/275
with either tier, rewriting 12 reads in its three Quick batches and 19 in its
one bounded Full batch. Those are actual per-batch sums, not native bytes or RSS.
The earlier matched 9bcd/b712 warm screen found Base +239,606 and Network +20,402
instructions from the reader policy, but Quick Acorn saved 66,416,769. Restricting
the pass deliberately gives up that Quick Acorn benefit and restores shipped
Quick behavior; bounded/explicit Full behavior stays intact.

Separate 0dea and fd66 all-empty first-visit studies differed by about +232M
Base, +9M Network and -58M Quick Acorn instructions. They are not a paired
reader-only comparison. Acorn's first visit includes four parses, so its whole
delta cannot be called preparation savings. The read-only source audit found
that removing the 21 reader/census lines makes the complete deferred-unit
producer function identical to fb14. This supports a narrow scope correction;
new total-cost and exact-payload measurements remain required. No universal or
all-mode improvement is claimed. See external
`bounded-integration/reader-tier-cost-audit.{md,json}` for pinned evidence.

## Why restrict the pass

The normal-environment 8171d719 control reduced the frozen Acorn workload's total
instructions by about 67 million (0.289%), but increased Base by approximately
663 thousand (0.241%) and Network by 27 thousand (0.056%). Base gained roughly
155 KB of batch native code. The broad pass created helpers for many globals that
were used only during startup, so code and instance metadata costs could exceed
the saved lookup work. Those measurements came from the controlled build; the
earlier stripped-environment build changed the native toolchain and is not used
for source-only attribution.

Loop containment is a static repetition heuristic, not a claim that a loop will
run or that a function called from another loop is cold. It requires no training,
workload names, compiler-tier change or runtime dispatch. The frozen workload's
verification helpers contain `Math` reads inside a `for` loop and `Array`/`String`
reads inside a `while` loop. The implementation does not name these functions or
globals. Actual candidate population counters must confirm the emitted selection
before performance acceptance.

## Cost and ownership

Let H be the number of distinct eligible names with a loop read in a batch.
The batch gets H readers and 2H mutable globals (one nullable Property root and
one epoch per name). It adds no resolver/reference-read/writer helpers. The former
all-name policy could add one reader plus three assignment helpers per name.
No retained helper or root is added for a cold-only name. Names used both inside
and outside loops reuse the already-needed reader without another root or helper.

Selection scans existing instructions and keeps one bounded set of canonical
integer keys. It replaces the former assignment-reference scan. When H is zero,
the pass returns before rewriting any body. Otherwise it reuses the existing
rewrite and record helpers; it adds no per-call allocations, copies, conversions,
host crossings or new guard conditions. The scratch set dies after compilation.
Loaded readers and roots live with their batch instance; stale Property records
may remain rooted until another access or teardown, bounded by H.

The retained record helper checks, epochs, accessors, TDZ, prototype/deletion
invalidation and lexical fallback are unchanged. Generic assignments keep their
original RHS ordering and attribute checks. Native cache dependencies, identities
and exact-state guards are unchanged; the normal new-build namespace invalidates
older generated code.

## Counters and validation

Existing `FERROSCRIPT_LAZY_STATS` enables one compile-time census line per Full-selected batch:
eligible generic read names/sites, selected names and rewritten read sites,
emitted reader helpers, record globals, and `reader_wasm_body_bytes`. The last
field is encoded locals/instructions in reader definitions, excluding body-length
prefixes, other module metadata and native code. Native code/file sizes and RSS
must be measured separately. Census traversals and Wasm parsing are skipped when
statistics are disabled, and Quick batches and native hits emit no such line.

Focused policy tests assert nested-loop selection, reuse outside the loop,
lexical exclusions, cold-name/root absence, generic assignments and unchanged
eager selection. The actual semantic fixture uses `for`, `while` and `do` reads;
emitted-Wasm assertions require its three readers plus a separately inherited
loop-read name and reject cold-name readers and all generated writer helpers.
That compiled test unit has four readers, eight globals and 268 reader-body
bytes. The executing mutation fixture has three readers, six globals and 201
reader-body bytes. These are focused fixture counts, not application estimates.

The existing six-fixture test still runs cold and twice from native caches in
fresh Stores under default and unoptimized options, including later lexical TDZ,
shadowing, builtin/accessor replacement, prototype exposure and RHS mutation.
The preceding all-tier checkpoint's focused checks passed: two policy tests, two integrated emitted-code/replay
tests (36 cold/native Store visits), and 16 JavaScript cases across default and
unoptimized configurations. Agent and diff checks passed. Earlier failed draft
checks are retained externally: a generated-writer assertion initially matched
the generic imported resolver, and the new diagnostic used an unsupported Range
method before switching to checked length conversion. No performance acceptance
is claimed by the structural counts alone; representative release measurements
remain pending.

The tier-scoped tests run process-stable controls in isolated child test
processes, never through concurrent environment mutation. Emitted-code coverage
distinguishes Quick (zero readers/record globals), explicit Full (four readers,
eight globals) and an actually eligible coalesced FSLAZY02 program with the Full
override off (the same four/eight). All retain inherited canonical dependencies
and generic assignments. Both tiers execute mutation, accessor, prototype,
lexical TDZ, eval, function identity and exact source-reflection checks cold and
from native caches in fresh Stores. Existing bounded-policy tests retain their
FSLAZY01/02, limit, overlap, tier/key and optimized/unoptimized replay checks.

The final tier-scope selection passed four `global_records` library tests (six
emitted-code configurations and 72 cold/native replay Stores), five existing
`lazy_coalesce` tests, and 16 JavaScript cases across default/unoptimized modes.
The initial coalesced fixture failed its eligibility assertion: two 40 KiB bodies
still occupied one ordinary group because splitting happens before the next
function. Increasing each test-only padding to 64 KiB created two real original
groups; the corrected test passed without any production-policy change. Both
logs remain under the external `full-readers/` evidence directory. No release or
performance claim is attached to these correctness checks.
