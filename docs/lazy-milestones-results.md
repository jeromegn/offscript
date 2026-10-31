# Initial warm comparison, 2026-10-31

This baseline does **not** demonstrate lazy beating eager. It establishes
equivalent-program comparisons against standard QuickJS-ng and identifies
different startup, parsing, verification and memory tradeoffs.

**Qualification added after the immutable v2 run:** browser/QJS rows below are
provisional. Stock QJS exposes a non-writable `navigator`, so the shim's `var`
assignment left its native user agent in place. Ferro used the intended Chrome
fixture. Same-host eager/lazy rows remain valid. Acorn's executed parser code
does not reference `navigator`; jQuery is parsed data, never executed. Common
v3 fixture normalization and complete promised-global audits are required before
new browser/QJS or cold comparisons. Raw v2 data and source hashes are unchanged.

Harness `4b9e8cb73d189261df11bc192f0e277aeea2bcdc`, controller SHA256
`b44c3ae6828088ae846894c44c73baebb7b93e327611d6c1bae123c088fe9187`.
Ferro compact source `53bffd6bf6756fea5a657b8bd2d32fe8c51d5c82`, release SHA256
`0b38d2249e35b2cd16f8dc5a33419671799faae718f1925de8f38bcf71a43d1f`.
Standard unpatched QuickJS-ng0.16.2 SHA256
`fdad083813a5c57dacc58f4ec3e82daeec8d3a5619965b5bb508e2dc2f7ef3be`.
Source/build details, exact input hashes and complete command/proofs are retained
under `/data/ferro-agents/lazy-advantage-20261031/milestones/`.

Each cell below is a three-trial median, ordered eager / lazy quick / QJS.
The same script bytes run in fresh processes, engine order rotates, Ferro has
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

QJS wins small startup and peak memory. Learned Ferro wins the large source's
pre-entry work because native code is ready; QJS executes its initialization
after entry faster. Acorn parsing favors Ferro, but its structural AST/token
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
