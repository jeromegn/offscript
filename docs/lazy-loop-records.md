# Deferred loop readers

Deferred batches now create global-record readers only for canonical names read
inside structured Wasm loops. All reads of a selected name in that batch share
the reader; other names keep `fs_global_get`. Assignment-reference resolution,
reads and writes remain on their existing runtime paths. Eager compilation keeps
its unrestricted `global_records::run` behavior.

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

Existing `FERROSCRIPT_LAZY_STATS` enables one compile-time census line per batch:
eligible generic read names/sites, selected names and rewritten read sites,
emitted reader helpers, record globals, and `reader_wasm_body_bytes`. The last
field is encoded locals/instructions in reader definitions, excluding body-length
prefixes, other module metadata and native code. Native code/file sizes and RSS
must be measured separately. Census traversals and Wasm parsing are skipped when
statistics are disabled, and native hits do not compile or emit these lines.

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
Final focused checks passed: two policy tests, two integrated emitted-code/replay
tests (36 cold/native Store visits), and 16 JavaScript cases across default and
unoptimized configurations. Agent and diff checks passed. Earlier failed draft
checks are retained externally: a generated-writer assertion initially matched
the generic imported resolver, and the new diagnostic used an unsupported Range
method before switching to checked length conversion. No performance acceptance
is claimed by the structural counts alone; representative release measurements
remain pending.
