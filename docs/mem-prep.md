# Executable streaming preparation

Branch `agent/mem-prep`, based on `05d2fbb9` after the required trunk merge.
The streamed parser now replaces whole-file preparation when explicitly selected.
It remains **off by default** pending automatic body selection, broader language /
Annex B coverage and the complete corpus gates. No unit format changes.

## Operation and ownership

Set `FERROSCRIPT_STREAM_SCOPE_BODIES` to sorted opening-brace byte offsets:
`30` for base.js, `838` for TypeScript, `9426` for the measured page prefix.
An empty value streams only the script root. `STREAM_SCOPE_REPLAY` is obsolete;
selected preparation now performs executable emission. Every attempt logs either
`fallback=none` or its reason before running the checked whole-file path.

The existing whole-list scan now retains ordered function hoists, simple
parameter names and argument/capture facts. The second parser pass resolves and
catalogs one statement, emits its bytecode and reachable child plans, links
owned placement records, then resets that statement arena. Deferred-body syntax
preparsing remains enabled. A selected function header arrives after its body;
provisional list IDs connect the body, parameters, captures and actual header.
Function/class IDs and constructor operands are remapped before publication.
Field discovery, initializer emission and reachable-body traversal share the
ordinary implementation. A failure drops the entire transaction before fallback.

Each list retains bytecode and owned name keys, with by-name Scope storage.
Hoists emit before statements; whole-list declarations establish var and lexical
slots before execution. Capture summaries determine return cleanup, so uncaptured
values do not remain rooted through escaping closures. Parameters observed by
mapped arguments retain their cells. Fragment semantic IDs, borrowed names,
cleanup ASTs and catalogs never survive the callback. Semantic scratch is reused
within the 2 MiB limit already enforced by replay; one oversized live statement
can exceed that limit. There is no new global cache or pool.

Static prefixes union short ASCII names inline instead of allocating UTF-16
buffers for every repeated spelling; general code-unit names retain exact order.
Streaming suppresses per-statement timing records, keeping one replay window.

Unicode source, nested selected contexts, named/async/generator selected functions,
non-simple/lexically enclosed parameters, dynamic scope, contextual deferred
packets, root resources and native helper ordinals retain the logged fallback.
These restrictions are guarded admission conditions, not partial executable
outputs. Automatic selection and removal of the second semantic scan remain
necessary before default enablement.

## Measurement

Final receipts: `target/mem-prep-stream/final-*`; frozen binary hashes are in
`binaries.sha256`. CPU 19 held `.measure-cpu-19.lock`. Seven timing/RSS samples
(median wall/faults, least RSS), three perf windows (median instructions/cycles).
Main probes resolve to `8d575829`, older than this session's merged base. The
same candidate binary with streaming disabled supplies the attributable control.
All caches are absolute, runtime/engine seeds warm, measured script units cold.
Shell dispatchers select explicit benchmark offsets; their overhead is included.
Python dispatch and mutable-binary intermediate results were discarded.

Builds use `scripts/agent-cargo.sh` with release-equivalent test262 overrides:
inherit release, opt-level 3 (including all packages and jawsm), thin LTO,
16 codegen units, no incremental/debug assertions/overflow checks. The embedding
probe uses the **system allocator**, matching supplied main; the CLI uses its
usual jemalloc. Earlier native-allocator probe results are not the comparison.

`tools/vs-quickjs.py`: wall seconds / peak MiB / process faults.

| Workload | Main | Candidate off | Streamed | QuickJS |
| --- | --- | --- | --- | --- |
| base prepare | .141 / 73.0 / 18,083 | .161 / 71.4 / 18,041 | .196 / 61.5 / 10,943 | .151 / 35.0 / 8,603 |
| TypeScript prepare | .211 / 98.1 / 25,130 | .243 / 95.5 / 25,209 | .297 / 86.6 / 18,709 | .224 / 66.2 / 16,636 |
| page prepare + run | .162 / 65.1 / 16,632 | .178 / 64.9 / 16,641 | .222 / 66.3 / 11,744 | .161 / 35.1 / 8,652 |

Interleaved `tools/rss-measure.py`, same binary off -> streamed:
base **70.4 -> 60.8 MiB**, **18,169 -> 10,914 faults** (-40%);
TypeScript **95.4 -> 84.9 MiB**, **25,209 -> 18,696 faults** (-26%).
Interleaved main -> streamed: base 72.9 -> 63.3 MiB / 18,131 -> 10,920 faults;
TypeScript 97.9 -> 87.0 MiB / 25,190 -> 18,679 faults.
Small-script RSS deltas are below the host's reliable resolution; no claim.
Page RSS has no established improvement despite a 29% fault reduction.

Bowser total-window / page process instructions, billions:

| Workload | Main | Candidate off | Streamed | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| base prepare | .872 | .893 | 1.585 | 1.588 |
| TypeScript prepare | 1.323 | 1.352 | 2.177 | 2.251 |
| page | 1.182 | 1.214 | 1.899 | 1.657 |

Corresponding candidate-off -> streamed cycles: base .624 -> .884G;
TypeScript .939 -> 1.337G; page .770 -> 1.048G.
Bowser preparation-window faults: base 14,587 -> 7,227 (-50%);
TypeScript 18,693 -> 11,980. These exclude earlier bootstrap faults.
The extra semantic pre-scan costs **.476G instructions** for base; replay costs
.875G. Timed stages were 46ms scan / 103ms replay / 153ms total preparation.
The CPU/instruction regression prevents default enablement. Replacing duplicate
semantic work with preparser facts is the next measured target.

Base streams 6,992 statements / 15,452 function records without fallback;
peak statement arena is 361,632 bytes. Page and TypeScript also complete without
fallback. TypeScript streams 5,326 statements / 21,454 function records, with
a 2,851,792-byte peak statement arena. Its initialization smoke prints
`5.6.3:function`. Page output matches main: `object,object,object,undefined`.
CLI ELF text: supplied main 71,920,621 bytes; candidate 70,889,655 (-1.43%),
including upstream/profile differences; this is not a streaming size claim.

## Validation and remaining work

The selected-IIFE regression covers forward/duplicate function hoists, vars,
TDZ across statements, captures, duplicate mapped parameters, cleanup, object
methods, private fields, static fields and constructor metadata. An escaping
class verifies delayed field captures after its enclosing function returns;
catalog capture facts augment the scope summary's return-cleanup facts. It passes
linked units at threshold 2 and independent units at `inf`, in both compiler
configurations, with zero independent native compilations. The root-streamed
filtered corpus covers 42 cases in each path without regressions.

Test262 `language/arguments-object` and
`annexB/language/statements/if`: 462/462 variants pass at both optimization
settings. Full language/ and annexB/ were not run. Broad correctness and
checkpoint gates belong to the integrator; default enablement is deferred.

Final `--lib`: 427 passed, 21 ignored. The external base oracle matches every
function's span, kind, strictness, parameters, normalized captures and global
capture policy against whole-file preparation. Final selected regression passes
encode-checked linked units at 2 and independent units at inf with zero native
compilations; release CLI execution also passes without fallback. The ordinary
whole-module JS regression passes both compiler configurations. Agent path and
whitespace checks pass. Full corpora and checkpoint gates were not run.

Next: replace the .476G-instruction pre-scan with preparser binding/hoist/use
facts, reuse statement semantic/catalog setup, add automatic selection of
eligible outer lists, then expand guarded helper/context support. Retained costs include runtime/code,
source/lexer storage, owned summaries/names, final bytecode/descriptors, largest
statement scratch and allocator capacity. Lower faults alone do not establish
lower resident memory or lower CPU time.
