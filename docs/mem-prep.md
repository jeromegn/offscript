# Tier 0 preparser memory and faults

Branch `agent/mem-prep`, starting at `34d3d5b3`. Reference probe is the supplied
`/data/ferro-agents/probes/tier0_prepare-main` (`de21a758`). No unit format change.

## Allocation attribution

`FERROSCRIPT_PREPARSE_STATS=1` now reports arena capacity, borrowed source bytes,
eager Body capacities and the largest remaining deferred-body AST ranges.
Scratch-only System GlobalAlloc instrumentation counted requested live/peak bytes
and traffic at phase completions; performance binaries do not include it.
Allocation capacity excludes malloc overhead/mapped code and is not RSS. All
scratch receipts/binaries live under `target/mem-prep-session3/`.

Base at the optional-step emission peak: 109.84 MB requested heap / ~99 MiB RSS.
Parse -> scopes -> catalog -> emission live requested bytes were
80.02 -> 90.94 -> 97.32 -> 109.84 MB; preparation returns with 39.66 MB and setup
with 37.47 MB. AST and semantics already die before setup; earlier setup release
cannot lower the preceding emission peak. Allocation attribution:

| Structure | Optional step MB | Method step MB |
| --- | ---: | ---: |
| AST used / capacity | 33.19 / 67.09 | 25.38 / 33.54 |
| AST within deferred body unions | 14.21 | 6.50 |
| semantic capacity | 10.43 | 9.34 |
| catalog capacity | 3.51 | 3.43 |
| scope packets | 1.44 | 2.42 |
| eager Bodies + root | 10.74 | 10.32 |
| compact creation plans | 0.164 | 0.174 |

Starting-head AST use was 33.96 MB, including 14.88 MB in deferred bodies.
Reusable catalog scratch was ~3.04 MB. The probe owns two 2.659 MB source Strings
(input and snapshot); parsing borrows the latter. Registry source, unit data and
Wasm copies arise later. Unused arena capacity must not be counted as resident
pages. Before methods, the largest deferred AST was a 147,328 B class method;
it is now AST-free. Remaining leaders include patterns, nullish syntax and try.

## First step: optional chains and delete

The syntax-only handler now accepts ordinary optional member/call chains and
non-name delete expressions. A chain remains an invalid assignment/update target
through all its suffixes; parentheses allow a new outer member target. Raw
optional new callees and tagged chains retain the complete parser. Bare delete
names also retain its strict-sensitive validation. Unsupported/contextual forms
continue to use the existing full grammar.

This removes scratch parsing/semantic work for the most frequent rejected token
in base (428 optional-chain rejection attempts at the starting head). The AST
allocation decrease is measured above; no persistent cache or new source copy.

Five interleaved release runs, CPU 11, one compiler thread, cached runtime;
Bowser configuration below. Instructions and faults are medians; cycles show
least/median. Whole-process RSS/faults use wait4. Other lanes remain active.

| Script/mode | I M | C least/median M | Process faults | RSS KiB |
| --- | ---: | ---: | ---: | ---: |
| base/main | 891.60 | 769.70/806.32 | 28,510 | 109,852 |
| base/optional | 908.69 | 746.20/953.69 | 24,607 | 98,984 |
| TypeScript/main | 1393.32 | 1150.44/1210.33 | 43,798 | 148,468 |
| TypeScript/optional | 1381.56 | 1036.93/1062.54 | 33,888 | 120,528 |
| dom-shim/main | 2.66 | 1.78/1.80 | 2,791 | 32,704 |
| dom-shim/optional | 3.04 | 1.96/2.07 | 2,780 | 33,864 |

Base instructions fall from the starting head's ~927.2 M to 908.7 M (-2.0%).
Versus main: base instructions +1.9%, faults -13.7%, RSS -9.9%; TypeScript
instructions -0.8%, faults -22.6%, RSS -18.8%. Base cycle medians are noisy and
need a repeat; least cycles improve 3.1%. Small-script overhead remains.
Raw five-run results: `target/mem-prep-session3/optional/{perf/results,rss}.json`.
Three-run release page medians: main 1,231.21 M instructions / 143,088 KiB
peak RSS; optional step 1,242.39 M / 130,240 KiB (+0.9% / -9.0%).

## Second step: templates and empty bodies

Untagged, unescaped templates now use the normal lexer without AST quasis or
cooked strings. Escapes/tags keep full parsing. A template suffix rejects the
handler even across a newline, preserving tag grammar rather than splitting it
through ASI. Empty `{}` bodies skip the speculative parser and redundant scope
packet; ordinary parsing plus the existing deferred leaf scan handles them.

Five further interleaved runs (same setup; other lanes active):

| Script/mode | I M | C least/median M | Process faults | RSS KiB |
| --- | ---: | ---: | ---: | ---: |
| base/main | 891.69 | 1134.94/1224.59 | 28,436 | 112,984 |
| base/templates | 894.82 | 738.83/1126.98 | 24,312 | 101,084 |
| TypeScript/main | 1393.16 | 1233.87/1244.78 | 43,796 | 150,156 |
| TypeScript/templates | 1361.88 | 1064.18/1316.11 | 33,466 | 120,264 |
| dom-shim/main | 2.66 | 1.91/2.47 | 2,792 | 34,436 |
| dom-shim/templates | 2.92 | 2.26/2.77 | 2,749 | 34,728 |

Base is now +0.35% instructions versus main, down 1.5% versus optional chains.
Process faults/RSS versus main are -14.5%/-10.5% (base), -23.6%/-19.9% (TS).
Page: 1,228.45 M instructions / 131,600 KiB peak RSS (-0.2%/-8.0% versus main).
Wall minima/medians: main 437/490 ms; optional 431/475; templates 273/276.
These wall and cycle differences are noisy; no firm speed claim.
Raw receipts: `templates/`, `page-{main,optional,templates}/` under the scratch root.

## Third step: ordinary methods and retention

Non-async, non-generator, simple-header ordinary class/object methods and
accessors can now use the same preparser. Constructors stay intact. Computed
owner bodies also stay intact; their nested functions remain eligible. Unique
parameters, class strictness, private/super context and unsupported syntax retain
the normal header/full-parser validation. Both full-source catalog oracles pass:
base has 10,956 AST-free bodies (starting head 5,071); TypeScript 13,548 (12,163).

A measured threshold transition mattered: TypeScript AST shrank 25.35 -> 23.99 MB,
falling below the old 24 MiB reuse cutoff. Reset retained a partly touched 16 MiB
chunk through setup, adding ~5 MB peak RSS despite less AST. Lowering the AST
reuse cutoff to 16 MiB restores the cold peak while keeping semantic/catalog
reuse, the overall 64 MiB cap, two-second idle release and explicit host release.
The existing oversized-arena test now checks a 20 MiB working set.

The shared main links advanced to `a71575b5` during the untrimmed-method run;
`methods/` is against that head, not de21a758. Later comparisons use frozen
versioned de21a758 probes. First five-run trimmed results (cycles noisy; own
class/object checks run on CPUs excluding measurement CPU 11 and sibling 27):

| Script/mode | I M | C least/median M | Process faults | RSS KiB |
| --- | ---: | ---: | ---: | ---: |
| base/main | 891.68 | 1334.03/1468.55 | 28,479 | 112,020 |
| base/trimmed | 889.27 | 1206.76/1217.77 | 22,223 | 93,308 |
| TypeScript/main | 1393.39 | 1490.70/1727.65 | 43,767 | 150,656 |
| TypeScript/trimmed | 1363.17 | 1258.40/1561.48 | 33,159 | 120,664 |
| dom-shim/main | 2.66 | 2.16/2.89 | 2,762 | 34,860 |
| dom-shim/trimmed | 2.92 | 2.48/2.70 | 2,787 | 35,480 |

Versus de21a758: base faults/RSS -22.0%/-16.7%; TypeScript -24.2%/-19.9%.
Page and repeated-worker measurements are in progress; repeat final measurements
without this lane's tests before handoff. Small-script +0.26 M instructions remain.

## Correctness and continuation

- Eight pool lifecycle tests pass. Four focused syntax-only unit tests pass, including expanded precedence and
  early-error oracles and a no-scratch-AST optional-chain example.
- Filtered linked corpus at 2 and independent corpus at inf: 24 cases each,
  zero failures; independent check asserts no native compilation below threshold.
- Whole-module preparser regressions: 20 variants pass (default/unoptimized).
- Template regression passes as an ordinary whole module.
- Template Test262: 114/114 pass, unoptimized and optimized
  (`20261106T212941.492569672Z`, `20261106T212955.507219231Z`).
- Test262 optional-chaining and delete: 179/179 pass, both unoptimized and
  optimized (`20261106T212217.300094579Z`, `20261106T212304.206040392Z`).
- Added `tests/js/tier0-preparse-optional-chains.js` for short circuiting, receiver
  preservation, computed calls, captures, deletion and guarded syntax negatives.

Class/object Test262 is still running against a frozen method binary. Next:
finish that check, repeated-worker validation and final measurements.
Integrator selection should retain the prior directories:
`language/statements/function`, `language/expressions/arrow-function`,
`language/statements/class`, `language/eval-code`, `language/statements/let`,
`language/statements/const`, `annexB/language`, `language/expressions/object`,
`language/statements/for-in`, `language/statements/for-of`, `language/statements/switch`,
plus `language/expressions/optional-chaining`, `language/expressions/delete`
and `language/expressions/template-literal`.
