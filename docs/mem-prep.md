# Preparation memory: reference compaction rejected

Branch `agent/mem-prep`, fast-forwarded from `e2364fd3` to trunk `38c6087a`.
This session lands regression coverage and the investigation below, **no
runtime memory optimization**. The attempted compaction was removed because
repeated resident-memory measurements regressed. No gate or runner changed.

## Landed coverage

Reapplied the sound session-14 oracle cases for unsupported regex and
`new.target` bodies. Added `tier0-preparse-compact-references.js`, covering
free reads/writes, mutable nested captures, escaped `arguments`, Unicode
spellings/source offsets, class-method arrows and class-context early errors.
Dynamic eval is feature guarded for ordinary whole-module execution.
The capture-layout reversal in `target/s14-wip.patch` was not reapplied:
it increases capture records and its earlier cycle measurements were mixed.

## Rejected experiment and cost model

`materialize_summary` is attributed 595 base preparation-window faults in
`docs/fault-sites.md`. Ordinary packet references only need the name, flags
and resolved reference ID; their 40-byte tuple also retains an AST span and
node ID. The experiment used 32-byte records, preserving full arena-owned
nodes only for `arguments` ancestry/early-error checks. Parser reference
counts were preserved for semantic reservations, and catalog analysis used
one shared implementation for full AST and packet references.

The first two trials compacted only the output and measured essentially flat
faults/RSS. Allocation accounting exposed why: in-place `Vec::collect`
retains the input allocation. Its 40-byte `SummaryReference` input therefore
kept the old capacity. Changing its immutable decoded spelling from
`Option<String>` to `Option<Box<str>>` also made the input 32 bytes. This
reduced actual packet capacity without a shrink/reallocation/copy afterward:

| Script | Packet capacity before → after | Extra arena bytes |
| --- | ---: | ---: |
| base.js | 2,875,424 → 2,588,832 B | 800 |
| typescript.js | 5,997,472 → 5,287,776 B | 64 |

Semantic and catalog capacity were unchanged. Names still borrowed source or
the parse arena; packet buffers still died before emission. The extra arena
nodes lived until the existing arena release/pool boundary. No new cache,
source owner, host/Wasm crossing, serialized format or cache identity existed.

## Measurements of the rejected candidate

Pinned reference `/data/ferro-agents/probes/tier0_prepare-main-38c6087a`;
release probes, CPU 11, Bowser configuration, one compiler/Rayon thread.
Two serial epochs, each five interleaved samples, after this lane's tests
finished. Other agents share the host. `prepare-measure.py` used
`instructions:u,cycles:u,page-faults`; `rss-measure.py` measured the process.
The table is epoch two, main → candidate. Faults and CPU times are medians;
RSS is the minimum of five process peaks; cycles show least/median.

| Metric | base.js | typescript.js |
| --- | ---: | ---: |
| Window instructions M | 845.756 → 845.363 | 1293.444 → 1292.038 |
| Window cycles M, least/median | 492.941/543.299 → 484.919/529.870 | 800.329/805.497 → 805.767/839.084 |
| Window faults | 15,670 → 15,676 | 19,944 → 20,154 |
| Process minor faults | 19,258 → 19,215 | 26,528 → 26,529 |
| Process user ms | 112.542 → 112.828 | 167.618 → 172.426 |
| Process sys ms | 33.884 → 33.802 | 51.681 → 46.888 |
| Peak RSS KiB | 78,576 → 80,952 | 103,004 → 104,544 |

Epoch one also raised RSS: 78,828 → 80,988 KiB for base and
103,320 → 104,976 KiB for TypeScript. Thus smaller live packet capacity did
not lower resident memory. Cycles/times varied; no speedup is established.
Generated Wasm stayed exactly 1,474,466 B and 1,936,529 B respectively in
both configurations and epochs. The experiment is not included in the commit.

## Validation and next step

The experimental full class runs, default and optimized, each had
16,617/16,645 passing variants, 24 existing runtime failures, four unsupported
variants and zero regressions against trunk's passing results. After the
input-stride correction, all 234 focused class/`arguments` variants passed
again in both configurations.

The experimental final build also passed seven summary/oracle tests, both
whole-module regression configurations, and the encode-checked filtered
corpora: threshold 2 linked, 54 cases/1,034 entries/382 compilations; independent
`inf`, 54 cases/no native promotions or first-use contexts. Filter:
`tier0-preparse,tier0-class,oxc-class-name`. Three catalog tests passed earlier.
After dropping the runtime edits, the landed coverage reruns the summary
oracles and whole-module regression. Full corpora, full `--lib` and checkpoint
gates remain the integrator's checks, as instructed.

Integrator Test262 directories: `language/statements/class` and
`language/expressions/class`.

Do not revive this compaction based on record size alone. Profile allocation
placement and overlapping lifetimes before changing these buffers again.
Catalog initialization (575 attributed faults) and scope-summary growth (221)
remain candidates from the existing profile; no reduction is claimed here.
Raw logs and the rejected patch are in `target/mem-prep-session15/`, including
`perf-compact-first.json`, `rss-compact-first.json`, `final-perf/results.json`,
`final-rss.json` and `rejected-compaction.patch`. Keep session-14 scratch separate.
