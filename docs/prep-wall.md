# Preparation wall: borrowed names and fixed-record placement

Branch `agent/prep-wall`; session baseline `886749ad`. One measured change set.

## Change and ownership

Name lookups used a temporary UTF-16 Vec for each new long/non-ASCII spelling,
then copied long catalog spellings into the request cache and separately scanned
function names for UTF-16 length. Borrow stable catalog spellings, reuse conversion
scratch, and cache address plus length. Transient Body names retain owned keys.
On this 64-bit host the key remains 24 bytes and its map entry remains 32 bytes;
length uses former value padding. No 32-bit layout/performance measurement.

Scratch retains at most 4 KiB between conversions; larger allocations are dropped.
The cache has one entry per distinct name used in this emission and dies with it.
No process/store cache, new root, or extended catalog ownership is introduced.
New canonical names still require module-owned UTF-16 bytes; static-prefix hits
borrow scratch for lookup. The UTF-8-to-UTF-16 lookup conversion remains on a
first miss, while subsequent function-name length uses reuse the cached count.

Deferred helper site records now write their 20 bytes into the packed unit,
removing one temporary allocation/copy per helper. The generic writer preserves
owned segments above 4 KiB and for ordinary modules. Unit format, ordering,
addresses, name aliasing and runtime ABI are unchanged; no cache identity bump.

## Release measurements

Built with `scripts/agent-cargo.sh rustc --release --example tier0_prepare`.
Five alternating samples, CPU 12, one compiler thread, cached fixed runtimes,
fresh per-script cache/Store. No own build or test overlaps the samples. Host is
shared; quiet conditions are not established. Events:
`instructions:u,cycles:u,page-faults`. The table is the direct setup window,
with least/median of five.
I/C are millions of instructions/cycles; F is page faults.

Probe/receipt directory: `target/prep-wall/s13/`. `baseline-probe` is 886749ad;
`narrow-probe` is the delivered code. Counters: `narrow/results.json`.
Synthetic `name-heavy.js` has 1000 declarations, alternating long ASCII and
non-ASCII names; its gain is not a general page-load claim.

| Source/config | I before -> after | C before -> after | F before -> after |
| --- | --- | --- | --- |
| dom-shim.js/cli | 0.551/0.552 -> 0.545/0.546 | 0.547/0.580 -> 0.484/0.590 | 10/11 -> 11/12 |
| dom-shim.js/bowser | 0.550/0.551 -> 0.544/0.546 | 0.518/0.549 -> 0.521/0.552 | 7/10 -> 8/12 |
| base.js/cli | 84.737/84.753 -> 84.614/84.623 | 64.960/78.433 -> 67.396/68.902 | 3362/3366 -> 3362/3363 |
| base.js/bowser | 84.729/84.745 -> 84.612/84.620 | 69.400/78.319 -> 63.636/75.549 | 3361/3365 -> 3364/3367 |
| typescript.js/cli | 136.260/136.272 -> 131.395/131.433 | 131.681/132.248 -> 128.550/143.105 | 5848/5850 -> 5847/5850 |
| typescript.js/bowser | 136.256/136.282 -> 131.412/131.431 | 117.182/133.251 -> 117.088/119.639 | 5847/5848 -> 5848/5849 |
| name-heavy.js/cli | 8.098/8.111 -> 6.878/6.881 | 2.593/2.609 -> 2.176/2.287 | 102/104 -> 105/105 |
| name-heavy.js/bowser | 8.089/8.106 -> 6.875/6.880 | 2.594/2.668 -> 2.177/2.257 | 99/103 -> 82/105 |

Whole preparation median instruction changes (CLI / Bowser):
- dom-shim.js: -0.033% / -0.151%
- base.js: -0.016% / -0.026%
- typescript.js: -0.356% / -0.359%
- name-heavy.js: -4.491% / -4.612%

Cycles vary substantially across runs; no general wall-time improvement is claimed.
Whole-preparation fault medians rise 205/228 on TypeScript (about 0.6%), while
setup fault medians are essentially unchanged; this is not a fault-count win.
Wasm byte length and native text length match the reference for every workload.
Host-probe ELF text grows 2204 bytes, data 488 bytes and BSS 1432 bytes (4124
bytes total, about 0.007%). This is fixed compiler cost, separate from unit data.

RSS uses `/data/ferro-agents/tools/rss-measure.py`, five samples, against
`/data/ferro-agents/probes/tier0_prepare-main` (de21a758). Its peak RSS statistic is
the **minimum** whole-process high-water mark, not phase-local live memory.
Receipt: `rss-narrow.json`. KiB; minor faults are medians:

| Source | Peak RSS main -> candidate | Minor faults main -> candidate |
| --- | --- | --- |
| warm.js | 267980 -> 267552 | 67424 -> 67551 |
| base.js | 270192 -> 270484 | 76469 -> 76586 |
| typescript.js | 300784 -> 300448 | 87336 -> 87605 |

Whole-process RSS includes runtime startup/compilation. Other five-sample runs
showed roughly 27–34 MiB shifts, including in the unchanged reference; no stable
RSS reduction is established. Fewer allocations alone do not prove less RSS.

## Correctness and handoff

All six focused `tier0::direct::tests` pass, covering packed/segmented equality, descriptor
base 37, leaf sharing/promotion, name-key ownership, unchanged entry size, scratch
bounds and canonical-byte independence. The new JS regression checks long ASCII,
astral, combining and empty function names plus a lone-surrogate property key.
Ordinary whole-module inferred function names for lone-surrogate keys have an
unrelated failure; the new fixture asserts the surrogate key/value only.

Focused corpus selection: `tier0-preparation-name-storage`,
`tier0-named-site-closures`, `tier0-direct-preparation`,
`tier0-direct-class-evaluation`. Threshold 2 uses encode checking; independent
inf checks no native compilation. Both compiler configurations pass: eight cases
at each setting. The ordinary whole-module JS case passes with exact stdout.
`scripts/agents.py check --path .` passes.
No checkpoint gate or Test262 run in this lane. Integrator Test262 directories:
`language/expressions/function`, `language/expressions/class`,
`language/literals/string`, `language/statements/block`.

## Remaining work and rejected experiments

Large symbolic Body instruction buffers, scope/layout tables, descriptor blocks,
and packed-data copies remain. Broad direct encoding and upfront packed-capacity
reservation were tried, then removed: TypeScript setup faults rose about 500 in
several variants; conservative reservation added about 1–2M setup instructions.
Receipts: `buffers/`, `reserved/`, `guarded/`, `final/` and corresponding RSS files.

Next: profile allocation locations and retained capacity before removing large
buffers. Establish phase-local memory alongside whole-process RSS, then design
an ownership/placement plan that avoids growth copies without retaining an
oversized buffer. Parse, semantic and catalog representations remain owned by
the preparser lane and were not changed here.
