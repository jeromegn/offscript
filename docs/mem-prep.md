# Bounded sparse streaming preparation

Branch `agent/mem-prep`, synchronized with `test262/trunk` at `75b47ba4`.
Automatic streaming remains enabled for scripts of at least 64 KiB. Explicit
brace offsets, `auto`, and `off` retain their meanings. `FERROSCRIPT_STREAM_GROUP`
selects 1–32 statements; the default is 32, with a 128 KiB live-AST flush limit.
A single oversized statement can exceed that limit. Wire format is unchanged;
the existing lazy cache identity remains v110.

## Implementation and costs

The earlier separate whole-file scope parse is already gone. This change batches
semantic/catalog setup while retaining validated closed-statement facts. Complex
statements use a borrowed sparse view; closed expressions and deferred leaves
supply their existing declaration/free-use facts. Their scopes and captures join
the local catalog before source-ordered emission. Hoists sort by source position
once, preserving duplicate function declaration order and binding initialization.

Source-ordered packet/function cursors replace four searches per statement.
Catalog storage and one scratch lease are reused within preparation; both clear
all statement state and independently discard capacities above 2 MiB. Scope
reuse keeps its existing bound. All AST/reference views die before group reset.
Only owned bytecode, catalogs, names and whole-list facts survive callbacks.
There is no new global cache, pool or source copy.

Plain objects use closed facts where safe. Methods, accessors, proto setters,
escaped keys, contextual syntax and lexical scopes retain general validation.
One-character ASCII names use a 128-bit set until final placement, including
NUL and DEL; UTF-16 fallback and final ordering remain exact. Repeated longer
names materialize only on insertion. Linking allocates IDs before importing
records, removing a redundant function-record copy.

Non-ASCII sources, unsupported environments, resources and helper ordinals retain
logged, checked whole-file fallback. Final base/TypeScript/page receipts report
`fallback=none`. Small drain scripts forced to an invalid explicit body offset
fall back as expected in focused tests.

## Measurements

Final frozen artifacts and hashes: `target/mem-prep-gate/{probe,cli}-deliver` and
`deliver-binaries.sha256`. References are frozen main `75b47ba4`, not mutable
probe symlinks. Canonical release builds; probe uses the system allocator, CLI
jemalloc. CPUs 14/15 held the prescribed locks. Runtime caches were seeded and
script units cold. Compilation memory is excluded from runtime RSS measurements.

Three-run median acknowledged preparation instructions, billions:

| Workload | Main | Final | QuickJS-NG |
| --- | ---: | ---: | ---: |
| base.js | .861335 | **.916070** | 1.587880 |
| TypeScript | 1.301751 | **1.379295** | 2.250815 |

Compared with the prior streaming receipt, base falls .969479 -> .916070G
(-5.5%). Same-session steps: plain objects .951269G; catalog reuse .946571G;
sparse groups .925790G; final .916070G. Base satisfies <=1.0G / <=11k faults.
The tighter main +5% preparation stretch remains unmet: base is **+6.35%**.
Interleaved base cycles .538429 -> .482784G; TypeScript .841376 -> .790173G.

Five-run interleaved RSS/fault comparison (`deliver-rss.json`), main -> final:

| Workload | Least peak MiB | Median process minor faults |
| --- | ---: | ---: |
| dom-shim | 34.285 -> 34.621 | 2197 -> 2167 |
| base.js | 72.301 -> 62.660 | 16490 -> **10601** |
| TypeScript | 97.344 -> 86.230 | 23527 -> 18793 |

The dom-shim failure is not reproduced: final gap **344 KiB**. No small-process
RSS win is claimed; these processes have several MiB of measurement noise.

Seven-run head-to-head (`vsq-deliver/vs-quickjs.json`): median wall seconds /
least peak MiB / median process faults, final versus QuickJS-NG:

| Workload | Final | QuickJS-NG |
| --- | --- | --- |
| base prepare | .133 / 62.7 / 10769 | .157 / 34.9 / 8604 |
| TypeScript | .267 / 86.5 / 18846 | .230 / 66.2 / 16638 |
| page | .151 / 64.6 / 11739 | .162 / 35.0 / 8652 |

Page instructions (`deliver-page/results.json`): main **1.168975G**, final
**1.224434G**, QuickJS **1.656770G**. Page cycles .680330 -> .629110G.
The exact shared-engine e2e harness confirms **1.169299 -> 1.224641G (+4.73%)**,
inside the 5% instruction budget; wall .1695 -> .1666s. Timing is noisy; final
head-to-head TypeScript remains slower than QuickJS. RSS remains higher throughout.

CLI ELF text 70,650,721 -> 70,677,525 bytes (+0.038%). Base unit size remains
285,282 bytes; TypeScript 355,899 -> 355,904 (+5 bytes). Output size is preserved.
Only the final receipts above are authoritative; earlier trials include a moving
main reference and an invalid relative-cache RSS invocation, which were excluded.

## Validation and handoff

Final focused stream/parser/scope/catalog and parallel determinism tests:
**19 passed, 3 optional external oracles ignored**. The base.js emission oracle
also passes against whole-file preparation, comparing all function/capture facts
and the exact static-name ABI. Grouped parser snapshots match whole ASTs at 2,
8 and 32 statements, and a 20,000-statement case bounds retained syntax.

Four stream fixtures pass encode-checked linked execution at threshold 2 in both
compiler configurations (8 variants). Finalize/object fixtures also pass
independent linking at inf (4 variants), asserting zero native compilation.
The JS fixture covers property ordering, computed/spread keys, sibling functions,
hoists, external captures, private fields, initializer state and ASCII/UTF-16
name unions. Ordinary whole-module JS variants pass too.

Final forced-root Test262: `language/expressions/object` and
`annexB/language/function-code`, **2411/2411 variants at each optimization setting**.
Agent-path and whitespace checks pass. No checkpoint gate or full corpus was run.

Integrator: run full encode-checked corpus at 2, independent corpus at inf,
`--lib`, and language/annexB at both settings before landing automatic streaming.
Remaining costs: largest-statement syntax, owned output/catalogs, symbolic name
linking, and fixed runtime/code memory. Next profile the remaining preparation
premium and TypeScript CPU; the broader QuickJS RSS goal remains open.
