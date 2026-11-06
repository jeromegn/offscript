# Lazy parsing memory spike

Parent: 21431579 (sessions 1–2, including the bounded compiler-thread pool).
This spike adds accounting, opt-in validated body eviction, and a guarded
literal-leaf preparser. It does **not** ship a general preparser or format change.
Default preparation still parses once without copying the AST.

## Cost model and accounting

Preparation runs once per script. Deferred AST, semantic and catalog allocations
overlap bytecode emission even for never-called bodies. Function counts alone
overstate the opportunity: large eager parents contain many nodes.

`FERROSCRIPT_PREPARSE_STATS=1` enables parser arena deltas for each block body and
concise arrow body. Deltas include nested bodies; the report sums the union of
ranges deferred by direct preparation, including first-call native bodies.
Parameters and outer headers are excluded unless inside another deferred body.
Speculative parse allocations and arena growth waste can be included. These are
allocation bytes, not a measurement of resident pages. No AST pointers survive
accounting. Semantic attribution counts actual Rust layouts, binding-map entries
and resolved-reference payload by owning scope. It excludes spare capacity,
hash control bytes, optional side tables and unassignable arena waste. Catalog accounting covers core
flat tables and owned names; class maps and the separate static-name prefix are
not included. Deferred catalog payload includes descriptors/captures that a full
implementation must retain in a compact form.

[Measurement summary](benchmarks/mem-prep-preparse.json) records the source hashes,
probe settings and medians. Diagnostic runs are separate from timed/RSS runs.

| Attribution (MiB) | base.js | typescript.js |
| --- | ---: | ---: |
| Full AST arena used | 42.94 | 51.48 |
| Deferred body arena | 24.97 (58.2%) | 32.87 (63.8%) |
| Semantic payload owned by deferred functions | 4.90 / 6.87 total | 8.29 / 11.90 total |
| Main semantic backing capacity | 20.53 | 26.16 |
| Deferred core catalog payload | 2.59 | 4.75 |
| Core catalog capacity + names | 3.42 | 6.81 |

Assigned payload totals are 32.46/45.91 MiB. For these accounted stores, a generous
ceiling for ideal RSS reduction is 48.09/63.77 MiB if all assigned bytes were
resident at peak (12,312/16,327 page equivalents). Body arena
alone is 6,394/8,414 page equivalents. The parent parse/scopes/catalog fault
windows were 10,929/3,496/1,375 for base and 12,931/5,796/3,519 for TypeScript:
15,800/22,246 faults across these phases is an even broader observed envelope,
not a body-specific count. Early-error checking and capture summaries remain
necessary; neither ceiling is a realizable saving without replacement metadata.

| Parent -> eviction | Instructions G | Cycles G | Window faults | Peak KiB |
| --- | ---: | ---: | ---: | ---: |
| base.js | 1.0001 -> 1.0661 | 1.3001 -> 1.5017 | 26,229 -> 32,174 | 137,940 -> 155,192 |
| typescript.js | 1.6139 -> 1.6682 | 1.9925 -> 2.1342 | 38,880 -> 42,860 | 171,760 -> 182,788 |

Eviction is rejected as a production optimization: copying the retained AST
adds first touches and overlaps the original arena. The literal path matches
only 2/4 functions, removing 160/256 arena bytes: no measurable RSS/fault win.
Its cycles vary within host noise. Default instructions differ by +0.03%/-0.03%;
faults are flat and RSS differs by +1.0%/+0.6%. All modes produce the same unit
sizes (1,608,157/2,488,052 bytes). No preparation improvement is claimed.

The ceiling charges all semantic capacity to removable work and overstates the
possible saving. Pages mix live data, unused capacity need not be touched, and
summaries still need memory. Allocator reuse and lifetime overlap prevent direct
RSS/fault predictions. Fixed runtime cost already exceeds QuickJS's small process.

## Chosen design

Use oxc grammar with **bounded parse-then-discard function scratch**. Emit compact
scope/declaration/free-use summaries before recycling each body. Keep root and
eager/contextual ASTs; reparse original ranges on first call. Unknown summaries
use full fallback. A separate general token/brace scanner is insufficient.

The eviction prototype tests the lifetime boundary using the current whole-script
validator as an oracle. It identifies independently deferred leaves, strips only
their statements, copies the remaining AST with semantic IDs intact, releases
the original arena, then performs ordinary reachable emission. Cached leaf
plans retain the exact original eligibility and sharing decisions. Methods,
constructors, computed contextual keys, expression arrows and functions with
children keep the general path. This **whole-script** stage materializes all
bodies once and keeps all scope facts: it tests shortening retention, not
avoiding first materialization.

`FERROSCRIPT_PREPARSE_COMPACT=1` enables eviction. Both modes are off by default.
The clone borrows source, but copies retained identifier/literal storage.
Temporary plans/arenas die with preparation. The existing 64 MiB pool cap,
two-second expiry and host release call remain. No new cache or execution roots
are retained; unit encoding and cache identity are unchanged.

`FERROSCRIPT_PREPARSE_TRIVIAL=1` instead enables a real, deliberately narrow
preparse boundary in vendored oxc: ordinary, synchronous functions with no
parameters whose entire body is a single return of an unescaped string,
non-leading-zero decimal integer, boolean, null, or no value. It uses the normal
lexer, enforces ASI and the closing brace, caps ranges at 32 KiB, and leaves all
other bodies to the full parser/checker. No statement/literal AST or semantic
references are built for accepted bodies. Free-variable summaries are provably
empty; headers and scope checks still run. Span/node-estimate/sharing records
feed existing deferred Leaf plans, and first call reparses original source.
Methods, constructors, async/generator functions, directives, escaped strings,
regexps, legacy numerals and every body with identifiers/bindings fall back.
This validates the parser-to-deferred-plan seam; it is not representative of
skipping the remaining 25–33 MiB of deferred AST. Compact mode wins if both flags
are set. Never hand these skeletal AST bodies to an eager emitter.

## Correctness requirements for bounded scratch

- Run the same grammar and regex validator through every skipped body before
  evaluation. Keep full fallback for any unsupported summary. Preserve duplicate
  declarations, parameter/body conflicts, labels, retroactive strict directives,
  Annex B declarations, private-name environments, `super`, `new.target`, await,
  yield and eval/with restrictions. Eviction keeps all checks; literal preparse
  accepts a context-independent production and falls back for everything else.
- Resolve free uses against enclosing scopes after local declarations are known.
  Propagate captures transitively and retain dynamic-eval/with and mapped-
  arguments facts. A name used only inside a skipped child must still force its
  outer binding into Scope storage. Eviction keeps the original scope facts;
  literal leaves have no references, declarations or parameter effects.
- Keep byte spans, UTF-16 positions, kind, length and strictness in descriptors.
  `Function.prototype.toString` reads the original registered source. Never use
  the stripped AST as the function's executable representation; only consume
  its precomputed deferred plan.

The parser/lexer share one arena lifetime; resetting it at function return is
unsound. Bounded scratch needs explicit ownership, owned diagnostics, and names
that outlive scratch. Slice-local semantics cannot establish outer lexical,
Annex B or class-private errors: merge scope summaries or fall back. Giant
functions still need a budget; use an AST-free handler sharing the grammar if
per-function scratch stays too large. Do not build a second general grammar.

## Validation and next step

Eviction: selected independent corpus at inf/2, both optimization settings,
encode check on. Literal preparse: the same selection at inf/2; 943/943 Test262
variants passed both optimization settings in language/statements/function and
built-ins/Function/prototype/toString. The JS regression covers cold captures,
mutation, strict/mapped arguments, source text, ASI, contextual keys and early
errors. Final fixture/ownership corpus checks passed. Test262 records are committed.
Next: general grammar-backed scope summaries with bounded body scratch; neither
prototype is a reason to enable lazy parsing by default.

Reproduce the focused cold comparison after building the release probe:

```
scripts/agent-cargo.sh rustc --release --example tier0_prepare
python3 bench/tier0/preparse-measure.py --parent PARENT_PROBE \
  --candidate target/release/examples/tier0_prepare --work target/preparse \
  --cpu 10 --repetitions 5 --attribution-phases SOURCE.js OTHER_SOURCE.js
```

Perf measures instructions:u,cycles:u,page-faults in the preparation window;
wait4 measures whole-process peak RSS/faults. Runtime seeding and diagnostics are
separate. Scratch: `target/mem-prep/session3/`. No checkpoint/full corpus was run.
