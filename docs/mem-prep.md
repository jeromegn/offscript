# Streaming preparation: BigInt key correction

Branch `agent/mem-prep`, merged with `test262/trunk` at `1cebd2ca`.
The diagnostics gate from `0774f3dd` is preserved. Streaming remains automatic
for scripts of at least 64 KiB; `FERROSCRIPT_STREAM_STATS` enables diagnostics.
The wire format is unchanged, so the lazy cache identity remains v110.

## Correction and cost

The rejected Test262 object case was an eager-compiler eligibility failure:
`oxc_classes::static_key` admitted Number literals but rejected BigInt literals.
The class method planner already obtains the exact normalized decimal key from
Oxc. Admit BigInt literal keys through the same class guard, including fields,
methods and accessors. No plain-object streaming eligibility change is needed.

The shared native static-key helper now borrows Oxc's normalized decimal digits
for literal BigInt keys. It interns that name during compilation, avoiding a
guest digit array, BigInt allocation and ToPropertyKey conversion per executed
literal definition. Radices and separators retain exact decimal spelling,
including values above the Number safe-integer limit. Computed keys keep their
existing runtime evaluation and conversion. There are no new caches, retained
roots, source copies or per-statement metadata. Class method names retain the
existing owned UTF-16 descriptor representation.

Earlier streaming work remains: one parser pass, bounded statement groups,
sparse semantic analysis, source-order linking and reusable catalogs/scratch.
The default group is 32 statements with a 128 KiB live-AST flush limit; one
oversized statement can exceed it. Reused catalog and scratch capacities clear
all statement state and discard capacities above 2 MiB independently.

## Correctness

Before the fix, `language/expressions/object` had 2250 passing variants and two
unsupported variants: `literal-property-name-bigint.js`, sloppy and strict.
After the fix, both optimization settings of the combined selection pass
**11585/11587** variants:

- `language/expressions/object`
- `language/expressions/class`
- `annexB`

The only unsupported variants are sloppy/strict
`class/elements/fields-run-once-on-double-super.js`. The unchanged pre-fix CLI
also reports both unsupported. The fixed BigInt case passes at both settings.

`tests/js/bigint-literal-property-keys.js` passes ordinary whole-module execution
in both compiler configurations. It covers literal/computed keys, large exact
values, radices, separators, Number exponent spelling, duplicate canonical keys,
property order, inferred names, methods/accessors, fields and destructuring.

The same fixture passes encode-checked linked tiered execution at threshold 2
(2 cases, 2 native compilations on a fresh cache), and independent linking at
inf (2 cases, zero native compilation). Forced streaming reports `fallback=none`.
Only the corrected focused corpus runs are authoritative; an earlier misplaced
filter briefly ran unrelated ignored probes and was discarded. No full corpus
or checkpoint gate was run.

## Measurements

Final artifacts/receipts: `target/mem-prep/{cli,probe}-final`,
`binaries.sha256`, `instructions/results.json`, `rss.json`,
`vsq{,-repeat}/vs-quickjs.json`, `key-cost/results.json` and
`page-final/results.json`. Frozen main references match versioned `1cebd2ca`
probes. CPU 15 held its prescribed lock throughout each measurement batch;
other lanes delayed acquisition. Our builds/tests finished before measurement.

The agent wrapper used release-equivalent overrides: opt-level 3 throughout,
thin LTO, 16 codegen units, disabled debug assertions/overflow checks, with its
required test262-cache feature. Probe uses the system allocator; CLI jemalloc.
Runtime caches were seeded and script units cold. Compilation memory is excluded
from process RSS. These receipts describe these binaries; do not infer a change
from the previous session's differently built .916G receipt.

Three-run median acknowledged Bowser preparation instructions, billions:

| Workload | Main | Branch | QuickJS-NG |
| --- | ---: | ---: | ---: |
| base.js | .861234 | .930995 | 1.587877 |
| TypeScript | 1.301978 | 1.398875 | 2.250811 |

Base is **+8.10%**, TypeScript **+7.44%** versus main: the instruction premium
is still open. Base remains below the <=1.0G / <=11k faults target. Median
base cycles .598891 -> .528639G; TypeScript .983254 -> .917240G.

Five-run interleaved process RSS/faults, main -> branch:

| Workload | Least peak MiB | Median minor faults |
| --- | ---: | ---: |
| print(0) | 30.98 -> 31.91 | 2182 -> 2138 |
| dom-shim | 31.71 -> 32.47 | 2255 -> 2210 |
| base.js | 69.91 -> 60.79 | 16540 -> 10812 (-34.6%) |
| TypeScript | 94.67 -> 84.50 | 23743 -> 18825 (-20.7%) |

Latest seven-run head-to-head (median wall seconds / least peak MiB / median
process faults), branch versus QuickJS-NG:

| Workload | Branch | QuickJS-NG |
| --- | --- | --- |
| print(0) | .015 / 35.1 / 2076 | .002 / 15.8 / 232 |
| dom-shim | .015 / 35.6 / 2152 | .002 / 15.8 / 267 |
| base prepare | .145 / 63.9 / 10620 | .167 / 35.0 / 8603 |
| TypeScript | .246 / 87.6 / 18759 | .245 / 66.2 / 16638 |
| page | .179 / 64.6 / 11736 | .177 / 35.0 / 8652 |

An earlier seven-run batch measured base .153/.169s, TypeScript .244/.251s,
and page .210/.183s. Page timing therefore has no demonstrated QuickJS win.
RSS varies by several MiB; no small-script RSS benefit is claimed. Faults and
RSS remain above QuickJS. Three-run whole-page instructions: main **1.168920G**,
branch **1.253115G (+7.20%)**, QuickJS **1.656023G**. Main and branch produce
identical page output. User-space cycles: 1.014083 -> .711330G; QuickJS .768913G.

The focused warmed native benchmark creates 20,000 objects with an exact large
BigInt literal key. Five interleaved runs against main: **224.998M -> 75.312M
instructions (-66.5%)**, cycles 60.492M -> 25.623M. Both print 199990000. Its
linked Wasm shrinks **7697 -> 7436 bytes**. This supports the literal-key cost
reduction; it is not a large-source preparation win or a resident-memory claim.
CLI ELF text is 70,592,873 -> 69,078,347 bytes; that whole-branch/build-layout
difference is not attributed to this narrow fix. No unit-format change occurs.

## Handoff

Run lane-check and merge-queue checks with the three Test262 paths above.
Next priorities remain preparation instructions back to main, Unicode replay's
shared source-position index, cross-statement lexical redeclaration and other
statement fallbacks. RSS/faults still exceed QuickJS on large sources. The
largest-statement AST, retained output/catalogs, symbolic linking and fixed
runtime/code memory remain costs.
