# Tier 0 preparser memory and faults

Branch `agent/mem-prep`, starting at `34d3d5b3`. Reference probe is the supplied
`/data/ferro-agents/probes/tier0_prepare-main` (`de21a758`). No unit format change.

## Allocation attribution

`FERROSCRIPT_PREPARSE_STATS=1` now also reports full arena capacity, source bytes,
eager Body buffer capacities and the largest remaining deferred-body AST ranges.
An isolated diagnostic build used a System GlobalAlloc wrapper to count requested
live bytes, peak bytes and allocation traffic at phase completions. This wrapper
is scratch-only (`target/mem-prep-session3/allocation-probe.rs`); measured release
binaries do not include it. Counts exclude malloc overhead and mapped code and
are not RSS. Timings and diagnostic walks were disabled for measurements.

Base after the optional-chain step, cached runtime, fresh compiler worker:

| Phase end | Live requested heap MB | RSS MiB |
| --- | ---: | ---: |
| parse | 80.02 | 74 |
| semantic | 90.94 | 82 (84 peak) |
| catalog | 97.32 | 88 |
| reachable emission | 109.84 | 99 peak |
| preparation returns | 39.66 | 70 |
| direct setup | 37.47 | 81 |
| frontend returns | 32.90 | |

At the emission peak: AST arena 33.19 MB used / 67.09 MB capacity; semantic
capacity 10.43 MB (5.76 MB live payload); catalog 3.51 MB; reusable catalog
scratch 3.04 MB; scope packets 1.44 MB; 1,978 eager Bodies and root 10.74 MB;
compact creation plans 0.164 MB. These have distinct owners. The probe holds two
2.659 MB source Strings (file input and snapshot); parsing borrows the snapshot.
A registry source copy is created after emission, not at this peak. Unit data
and Wasm are likewise built after preparation releases syntax.

The AST/semantic lifetimes already end before setup. The >24 MiB AST arena is
released completely, while bounded semantic/catalog buffers return to the
existing 64 MiB, two-second-idle pool. Releasing syntax at setup cannot reduce
the earlier emission peak. Unused arena capacity is virtual allocation capacity;
it must not be added to resident use as though every byte were touched.

Before this step, deferred functions still contained 14.88 MB of AST allocations
(out of 33.96 MB total). After: 14.21 MB (out of 33.19 MB). Body-range counters
count disjoint unions rather than nested functions twice. The largest remaining
deferred body allocates 147,328 B at source offsets 1,739,557..1,752,100. Retained
AST, eagerly emitted bytecode, then semantic tables are the largest live items;
the catalog is smaller. Raw diagnostic receipts are under `target/mem-prep-session3/`.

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

## Correctness and continuation

- Four focused syntax-only unit tests pass, including expanded precedence and
  early-error oracles and a no-scratch-AST optional-chain example.
- Filtered linked tier 0 corpus at threshold 2: 20 cases, zero failures.
- Template regression passes as an ordinary whole module.
- Template Test262: 114/114 pass, unoptimized and optimized
  (`20261106T212941.492569672Z`, `20261106T212955.507219231Z`).
- Test262 optional-chaining and delete: 179/179 pass, both unoptimized and
  optimized (`20261106T212217.300094579Z`, `20261106T212304.206040392Z`).
- Added `tests/js/tier0-preparse-optional-chains.js` for short circuiting, receiver
  preservation, computed calls, captures, deletion and guarded syntax negatives.

Next: guard ordinary method preparsing, the largest remaining deferred AST
category, then finish independent/whole-module checks and a measurement repeat.
Integrator selection should retain the prior directories:
`language/statements/function`, `language/expressions/arrow-function`,
`language/statements/class`, `language/eval-code`, `language/statements/let`,
`language/statements/const`, `annexB/language`, `language/expressions/object`,
`language/statements/for-in`, `language/statements/for-of`, `language/statements/switch`,
plus `language/expressions/optional-chaining`, `language/expressions/delete`
and `language/expressions/template-literal`.
