# Initial warm comparison, 2026-10-31

This baseline does **not** demonstrate lazy beating eager. It establishes
equivalent-program comparisons against standard QuickJS-ng and identifies
different startup, parsing, verification and memory tradeoffs.

**Qualification added after the immutable v2 run:** browser/QJS rows below are
provisional. Stock QJS exposes a non-writable `navigator`, so the shim's `var`
assignment left its native user agent in place. Offscript used the intended Chrome
fixture. Same-host eager/lazy rows remain valid. Acorn's executed parser code
does not reference `navigator`; jQuery is parsed data, never executed. Common
v3 fixture normalization and complete promised-global audits are required before
new browser/QJS or cold comparisons. Raw v2 data and source hashes are unchanged.

Harness `4b9e8cb73d189261df11bc192f0e277aeea2bcdc`, controller SHA256
`b44c3ae6828088ae846894c44c73baebb7b93e327611d6c1bae123c088fe9187`.
Offscript compact source `53bffd6bf6756fea5a657b8bd2d32fe8c51d5c82`, release SHA256
`0b38d2249e35b2cd16f8dc5a33419671799faae718f1925de8f38bcf71a43d1f`.
Standard unpatched QuickJS-ng0.16.2 SHA256
`fdad083813a5c57dacc58f4ec3e82daeec8d3a5619965b5bb508e2dc2f7ef3be`.
Source/build details, exact input hashes and complete command/proofs are retained
under `/data/ferro-agents/lazy-advantage-20261031/milestones/`.

Each cell below is a three-trial median, ordered eager / lazy quick / QJS.
The same script bytes run in fresh processes, engine order rotates, Offscript has
fully learned native caches and QJS compiles source each process. No profile,
OS-cache flush or hidden iteration variation. CPU9, controllerCPU0, 4GiB/no swap,
TIMINGS=0. All36 normal trials and ranges remain; no retries or cherry-picking.

| Program | Exec→result ms | Exec→program done ms | Instructions M | Peak MiB |
|---|---|---|---|---|
| Network startup | 5.86 / 6.19 / 1.95 | 5.86 / 6.19 / 1.95 | 51.672 / 53.354 / 16.963 | 23.71 / 24.82 / 3.54 |
| YouTube base startup | 28.90 / 33.73 / 145.19 | 28.90 / 33.73 / 145.20 | 281.500 / 320.812 / 1909.731 | 57.60 / 65.79 / 34.79 |
| Acorn/jQuery | 264.62 / 267.73 / 320.41 | 1471.88 / 1482.83 / 1564.89 | 23004.343 / 23221.431 / 21139.242 | 437.79 / 439.42 / 152.73 |

These clocks are externally observed stdout receipts after a common pre-exec
timestamp, with intervals up to5.06ms. They are upper bounds on emission, not
exact CPU instruction timings. Program done differs from exit: observed common
chain-exit medians for Acorn are1531.67/1543.39/1707.40ms, including teardown.
Child CPU medians are about1525.7/1526.9/1690.4ms. Whole-process counters include
the common small launcher/helper and engine cleanup.

QJS wins small startup and peak memory. Learned Offscript wins the large source's
pre-entry work because native code is ready; QJS executes its initialization
after entry faster. Acorn parsing favors Offscript, but its structural AST/token
checksum favors QJS: first verified medians are493.86/494.47/472.93ms. Later
three parses plus final check take981/988/1092ms internally. Thus startup,
parsing and the complete program must not be conflated.

The v2 Acorn driver retains `__first` through later work although only its digest
is needed. First and last ASTs remain reachable between calls, with a new AST
under construction during the next parse. This bounded retained work contributes
to peak memory and is not evidence of a runtime leak. Any released-first-AST
driver must be a new source version rerun in every engine; v2 stays immutable
for primary runtime-candidate comparisons. The checksum omits location objects
and comment text, so it is not exhaustive AST equality.

Every eager trial proves native loading without source compilation. Every lazy
trial proves zero compiler attempts and0(control)/1(network)/12(base)/3(Acorn)
native hits with matching batch-request traces. The zero-request control is
not a target-program win. Base logical cache contents are144.81MiB eager and
60.18MiB lazy, including duplicate aliases; these are not unique code size,
resident memory or physical I/O measurements.

Full evidence: `warm-compact-first/{REPORT.md,results.json,summary.json,plan.json,
sha256.json}`, with raw per-trial logs. The initial result leaves the explicit
lazy-over-eager goal open. Shared-stub/runtime work and a separately named full
tier are follow-up hypotheses, not claimed improvements.

## Supplementary cached QuickJS control

The corrected v3 fixture also runs as a classic global script from prepared
QuickJS bytecode. This materially changes the large-startup comparison: source
compilation on every QuickJS process is not its only possible deployment model.
No Offscript row was measured in this supplementary window, so it establishes the
cached-QJS baseline rather than a final interleaved engine ranking.

Controller `e25f62dc1e5cd7e4883f2f081f6b1a9b61ba657c` (SHA256
`6c19b4c0519f53081b6fedb3239b02de036f1737d58c7d4e48e97d8a72cce0eb`)
ran all36 trials successfully with zero active-build observations. The stock
binary above uses `--script`; helper source and known-bytecode modes share the
same pinned core/flags and helper executable SHA256
`d649716e11435ed4080db2a1b49a27f00bedfa622ae99608c2fdbb595e322285`.
The v3 source manifest is SHA256
`951f2cfec95f96ec90fa5d9babc716248a980426422d33150d9761aaf5f97c9e`.
All rows use identical programs, common prepared cwd, CPU9/controller0 and
normal TIMINGS=0; the helper requires exact source1/bytecode0 top-level compile
proofs as well as successful exit, output and milestone checks.

Each cell is a three-trial median, stock source / helper source / known bytecode.

| Program | First JS ms | First result ms | Program done ms | Chain exit ms | Instructions M | Peak MiB |
| --- | --- | --- | --- | --- | --- | --- |
| Network startup | 1.950 / 1.966 / 0.976 | 2.124 / 2.166 / 1.186 | 2.129 / 2.171 / 1.186 | 8.460 / 8.449 / 7.440 | 22.171 / 22.171 / 7.499 | 4.004 / 4.012 / 3.707 |
| YouTube base startup | 141.264 / 141.025 / 19.159 | 145.121 / 144.989 / 23.965 | 145.130 / 144.999 / 23.976 | 160.109 / 160.458 / 37.281 | 1909.492 / 1909.385 / 180.880 | 34.852 / 34.859 / 26.441 |
| Acorn/jQuery | 9.613 / 9.896 / 2.319 | 317.073 / 319.028 / 296.160 | 1556.964 / 1556.601 / 1605.806 | 1698.278 / 1700.311 / 1750.812 | 21146.650 / 21153.955 / 21192.374 | 152.777 / 152.801 / 151.813 |

Bytecode reaches Acorn's first parse result sooner, but does not improve the
complete program in this sample. First verified medians are462.104/463.417/
451.514ms and the later three-parse batch medians are1094/1095/1143ms. Both the
favorable first milestone and unfavorable later work remain visible; the bounded
retained-first-AST behavior is unchanged. Full ranges, cycles, CPU and receipt
intervals are in `warm-classic-qjs-first/summary.json`.

Known bytecode is explicit artifact distribution, with full controller SHA
preflight outside per-process clocks and no source reopening by the loader.
It does not implement Offscript's automatic source-keyed invalidation policy.
Preparation compilation/serialization/fsync costs are separate, not free:
the helper's functional diagnostic preparation records include base1.895G
instructions/43.90MiB HWM. Those preparation wall observations are not normal
timing claims. Base artifacts occupy9,632,521bytes versus2,678,079source bytes;
Acorn1,092,248 versus537,265bytes, retaining source/debug information. No OS
cache flush was performed. Full evidence is `warm-classic-qjs-first/` and the
separate `qjs-classic-validation/run-2/` artifact index under the campaign root.

## Incomplete batch-size cohorts

The borrowed release's exploratory runtime-only source-cold base observations
were eager24.549s/1016.86MiB, lazy16KiB12.021s/395.00MiB,
lazy64KiB13.798s/400.72MiB and lazy256KiB19.011s/406.21MiB. These are single
observations, not repeated latency claims. Batch modules include3679/5306/10102
functions respectively, so smaller batches reduce uncalled-neighbor compilation
for this startup. Acorn uses all361 deferred functions at every tested size.

The 16KiB learned series stopped on its first base visit:28 hits/3 compiler
attempts. A separately prepared64/256KiB cohort then stopped on base256
repetition3:2 hits/4 attempts,74.419G instructions and6.470s chain exit, despite
successful guest output. All successful visits and both failed samples remain;
neither incomplete cohort is summarized using only successful rows.

Read-only record comparison recovered originals only after exact population-SHA
matching. In the256KiB failure, batch starts/table lengths matched, but positive
canonical-name dependencies moved4bytes, correctly rejecting embedded addresses.
Equal rounded batch starts alone do not prove stable runtime-name dependencies.
The lazy-over-eager goal remains open; final balanced selection needs robust
fresh-process coverage and repeated cold/warm evidence on the final candidate.
See `batch-cold-screen-first/REPORT.md`, `batch-warm-screen-first/` and
`batch-warm-64-256-independent/{REPORT.md,forensics-b256/comparison.json}`.
