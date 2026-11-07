# Incremental eager statement parsing

Branch `agent/mem-prep`; merged `test262/trunk` in `7a978b4b`.
This session delivers the parser API and its ownership/grammar tests.
**Preparation does not use it yet. The 55 MiB / 13k-fault target is unmet.**
The earlier statement-region experiment remains opt-in and disabled by default.

## Interface and ownership

`oxc_parser::Parser::parse_statements(body_starts, callback)` streams the script
root and selected function bodies. `body_starts` contains sorted, unique source
offsets of opening braces, supplied by the consumer's future pre-scan. This
covers base.js's ordinary IIFE (byte 30) and TypeScript's arrow IIFE (byte 838).
Other function bodies remain ordinary, indivisible AST subtrees of a statement.

Callbacks receive list begin/end events, directives, and direct statements.
A higher-ranked callback lifetime prevents borrowed AST nodes or spellings from
escaping. Consumers can retain owned facts or speculative emitted bytecode.
The result contains diagnostics and `needs_full_parse`, never a partial Program
that could accidentally be passed to whole-program semantic analysis.

Each active selected list owns one boxed scratch allocator. Statements parse
into it; the parser restores the parent allocator before the callback, removes
completed parser-owned roots, then resets scratch before the next statement.
Nested selected bodies have separate scratch, preserving their parent's live
headers and expressions. Normal chunks are reused. Capacity above 2 MiB after
reset is discarded, bounding idle capacity rather than pooling large buffers.
There is no global cache, persistent pool, source copy or AST clone.
Each direct statement incurs one callback/reset; list selection binary-searches
the borrowed offset slice once per function body. Ordinary parsing adds only
optional-state checks and one optional reference to parser state.

Directive headers move into the parent list: their raw text borrows source and
their decoded strings belong to the stable lexer allocator. Node IDs remain
monotonic. Cover-initializer roots are diagnosed and removed at complete
statement boundaries, preserving outer covers around a selected body. Error
payloads become owned diagnostics before scratch retirement. These conversions
occur only on error paths. Lexer spellings, comments and parent headers remain
stable for the parse; TypeScript retains about 3.15 MB used in this allocator.

The parser cannot publish callbacks transactionally across arbitrary grammar
rewinds. A rewind crossing an event, including an empty body's begin event,
sets `needs_full_parse`. Missing requested bodies also require fallback. The
consumer must discard speculative output and re-run the ordinary parser in
these cases or on diagnostics. Non-script/TypeScript goals and malformed
selection lists return `None` without callbacks. Body preparse options are
explicitly disabled until their packet ownership protocol is integrated.

Whole-list hoisting, scope resolution, strict/contextual early errors and
catalog construction remain the consumer's responsibility. No runtime path
bypasses the existing complete analysis. No unit format/cache identity changes.

## Measurements

CPU 18 under `/data/ferro-agents/tools/.measure-cpu-18.lock`; seven interleaved
RSS runs (least peak, median process faults), three perf runs (median parser
window instructions). `examples/tier0_stream_parse.rs` compares the same
executable/allocator, with input reading outside the acknowledged parse window.
These are **parser-only** measurements without runtime, scopes, catalog or
emission. Normal nested bodies are fully parsed in both modes; deferred-body
preparsing is disabled. They do not establish preparation RSS or CPU savings.

| Source / parser | Peak MiB | Process faults | G instructions | AST storage |
| --- | ---: | ---: | ---: | --- |
| base / whole | 47.28 | 11434 | 0.214102 | 43.49 MB used |
| base / root only | 47.21 | 11432 | 0.214178 | 43.47 MB largest statement |
| base / root + IIFE | 20.24 | 1231 | 0.215390 | 1.05 MB largest statement |
| typescript / whole | 61.01 | 14953 | 0.297087 | 52.34 MB used |
| typescript / root only | 61.00 | 14963 | 0.297166 | 49.19 MB largest statement |
| typescript / root + IIFE | 23.59 | 6604 | 0.298056 | 10.84 MB largest statement |

Root-only streaming confirms that the single outer IIFE remains indivisible.
Streaming its body reduces faults substantially while instructions rise 0.60%
for base and 0.33% for TypeScript. Remaining peaks include source, stable lexer
storage, parent headers, largest statement/chunk capacity and allocator retention.
In the final repeat, base user/sys CPU changed 22.34/18.73 → 18.92/2.96 ms;
TypeScript 29.80/26.82 → 27.29/12.79 ms. Wall timings on this host remain noisy.

Full preparation, compared to pinned supplied main `9ac4339f`, still uses the
whole-file path. Results include upstream changes brought in by the merge;
none of these deltas can be attributed to enabling streaming.

| Bowser preparation | Peak MiB main → branch | Faults | G instructions |
| --- | ---: | ---: | ---: |
| base | 78.79 → 75.38 | 19095 → 19084 | 0.845752 → 0.841642 |
| typescript | 102.84 → 100.04 | 26378 → 26218 | 1.293260 → 1.283905 |

`vs-quickjs.py`, CPU 18, seven runs, F/Q: base wall 0.309/0.438 s,
RSS 75.4/35.0 MiB, faults 19089/8603; TypeScript 0.547/0.517 s,
100.0/66.2 MiB, 26215/16636; page 0.188/0.171 s, 67.5/35.1 MiB,
16907/8652. These noisy walls establish no page-speed win.
ELF text main → branch: 72,603,939 → 71,770,843 B; data −6,792 B,
bss +136 B, including upstream merge changes. Unit formats are unchanged.
Receipts: `target/mem-prep-stream/{parser-measure,prep-perf,prep-rss,vsq}`.

## Correctness and handoff

Five focused parser protocol tests pass: exact AST snapshots (including node
IDs), nested selected lists, reentrant parser callbacks, directives, syntax
error parity, real cover-grammar rewind fallback, and 20,000 statements whose
scratch/stable used storage each stays below 8 KiB. External complete-AST
oracles pass for base.js and TypeScript, with `MALLOC_PERTURB_=165`.
An accidentally unfiltered library run was stopped; it is not validation.

Selected Test262 directories: `language/statements/block` and
`annexB/language/statements/if`: 42/42 variants pass in both default and
optimized configurations. These validate the unchanged whole-file compiler
path; they do not substitute for semantic/emission tests of future integration.
Filtered encode-checked corpora pass: 36 linked cases at threshold 2 (445
interpreter entries, 138 compilations), and 36 independent cases at `inf`,
zero regressions. Filter: `tier0-statement-regions,tier0-preparse,tier0-annex`.
For the earlier unmerged regional ownership work, retain integrator selections
`language/statements/try` and `language/expressions/class/elements`; those were
covered in the prior session, not rerun here. Full language/annexB suites, full
corpora and full `--lib` remain integrator work.

Next: add whole-list eager scope summaries without retaining a complete AST,
then adapt the consuming emitter to request streamed statements and attach their
semantic IDs from those summaries. The current preparser's 32 KiB speculation
window cannot summarize these large eager IIFEs. Preserve its general grammar
fallback; do not pass emptied streamed bodies to the existing semantic/catalog
pipeline. Admission failures and rewinds must roll back all emitted descendants.
The measured 43.49 → 1.05 MB base AST storage supports this integration; it does
not prove a 55 MiB compiler peak until those stages run together.
