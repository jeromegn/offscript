# WP2: engine-owned compact source positions

Session base: `f8a3ce3c`, merged from `test262/trunk` first; final trunk merge
`56e02f2f` adds the other lane's streaming-name changes. This is one
independent metadata migration; the compatibility eval compiler remains.
Receipts and scratch: `target/wp2-positions/`. Nothing pushed.

## Change and cost model

`lazy::SourceIndex` now accepts scalar line/column numbers and returns the
existing engine-owned `function_catalog::Position`, including exact byte and
UTF-16 offsets. Only the compatibility shell constructs a Boa Position.

The index is created once per compatibility source/shell, reused during span
restoration and selection, then dropped with compile bookkeeping. It owns two
vectors, not source text. Previously every line retained three machine-word
offsets, even though only the scalar offset was needed. Lines now store one
u32. Sparse non-ASCII corrections use three u32 offsets rather than usize.
Checked oxc source bounds guarantee those offsets fit; construction checks the
byte length before narrowing. Each lookup still uses two binary searches.

On this 64-bit host, actual element sizes are 24 -> 4 bytes for line starts
and 24 -> 12 bytes for corrections. The large-position regression records
actual vector capacities: a 0.8125 MiB ASCII fixture uses 1 MiB of tables
versus 6 MiB with the old element layout at those capacities; a 1.3125 MiB
Unicode fixture uses 7 MiB versus 18 MiB. These are allocation-layout results,
not whole-process RSS measurements. The SourceIndex struct itself remains
56 bytes. No new source copies, per-lookup allocations, caches, pools, or roots.

Ordinary page preparation already avoids this compatibility index, so no
broad preparation RSS/CPU win is expected. Existing parser/scope graphs and
reconstructed summary trees remain the main compatibility costs. No unit
format changed; no cache identity change is needed.

## Correctness

- Three source-position tests pass, including large scalar/UTF-16/byte offsets,
  astral/BMP characters, CRLF, lone CR/LF, Unicode separators, and EOF.
- All seven shell tests pass: exact restored spans, lexical witnesses,
  compact/general selection equivalence, binding facts and native execution.
  Together these are eight distinct focused library tests.
- Position/shell tests and both filtered corpora pass again after the final
  trunk merge. All three ordinary `function-tostring*` regressions pass.
- Filtered shared corpus: eight cases at threshold 2; 67 interpreter entries,
  25 compilations, zero failures. The encoder-checked rerun also passes eight
  cases with zero failures.
- Filtered independent corpus at infinity: eight cases, zero regressions;
  zero heat promotions, first-use native contexts or first-call native bodies.
- Test262 before the final trunk merge: 610/614 at both optimization settings
  for toString and eval-code.
  The four failures match the previous lane receipt: sloppy/strict variants of
  `direct/new.target-arrow.js` and `direct/super-call-arrow.js`.
- The initial misplaced filter started broader library runs; both were stopped.
  The final focused commands place the filter after `--`.
- `scripts/agents.py check --path .` and `git diff --check` pass.
  No checkpoint gates, full corpora, or full Test262 were run.

## Measurements

All experiments used CPU 15 under its host-wide flock. Measurement binaries
use release-equivalent profile overrides through `scripts/agent-cargo.sh`
(inherit release, opt-level 3 for root/dependencies, thin LTO). The wrapper adds
`test262-cache`; it is unchanged. Requested main symlinks resolve to
`6a73e37f`, before the preceding diagnostics cleanup, so this comparison
cannot isolate this patch. Measurements precede the final trunk merge. A
matching-profile control rebuilt the exact pre-change `f8a3ce3c` source with
the same settings, confirming no instruction regression from this patch:

Three-run medians, Bowser preparation window:

| Workload | Instructions G, main -> current | Cycles G | Window faults | Wasm bytes |
| --- | --- | --- | --- | --- |
| base.js | 0.8609 -> 0.8792 | 0.4870 -> 0.4994 | 7,186 -> 7,190 | 285,282 unchanged |
| typescript.js | 1.2687 -> 1.2969 | 0.8173 -> 0.8201 | 11,133 -> 11,118 | 355,904 unchanged |

Whole-process preparation, five interleaved pairs: least peak RSS and median
faults/CPU. These are separate from the preparation window above.

| Workload | RSS KiB, main / current | Faults | User+sys ms |
| --- | --- | --- | --- |
| print(0) | 28,956 / 31,392 | 1,677 / 1,649 | 12.01 / 12.03 |
| base.js | 58,888 / 55,132 | 10,072 / 10,144 | 128.59 / 128.60 |
| typescript.js | 81,012 / 80,964 | 17,364 / 17,375 | 206.37 / 209.69 |

`vs-quickjs.py`, seven runs per binary: page main/current/QuickJS wall medians
0.162/0.159/0.175 s; RSS 65.0/65.3/35.1 MiB and faults
11,583/11,605/8,680. Current base/TypeScript preparation wall times are
0.130/0.210 s versus QuickJS 0.161/0.240 s. No broad RSS/CPU win is claimed.


| Matching-profile control | Instructions G, before -> after | Cycles G | Window faults |
| --- | --- | --- | --- |
| base.js | 0.8792 -> 0.8790 | 0.4870 -> 0.4887 | 7,160 -> 7,038 |
| typescript.js | 1.2970 -> 1.2968 | 0.7981 -> 0.8082 | 11,246 -> 11,119 |

Five interleaved whole-process control/candidate pairs: base RSS
62,212/61,692 KiB, faults 10,051/10,063, user+sys 124.46/126.05 ms;
TypeScript RSS 84,976/83,780 KiB, faults 17,294/17,098, CPU 203.70/204.32 ms.
Repeated page: control/current wall 0.161/0.160 s, RSS 66.2/65.3 MiB,
faults 11,605/11,604. These RSS differences are below the host's 3 MB noise
threshold. The earlier +2.1–2.2% instruction difference against main is not
caused by this patch. Only source-index storage reduction is established.

## Remaining Boa inventory and next step

Owned-file `boa_ast`/`boa_parser` occurrences: **87 -> 85**.

| File | Remaining |
| --- | ---: |
| src/lazy.rs | 38 |
| src/function_catalog.rs | 0 |
| src/function_catalog/boa.rs | 10 |
| src/lookups.rs | 0 |
| src/tier0/prepare.rs | 34 |
| src/tier0/catalog.rs | 1 |
| src/instruction_facts.rs | 0 |
| src/oxc_module.rs | 0 |
| src/script_frontend.rs | 2 |
| src/syntax_support.rs | 0 |

SourceIndex is parser independent; remaining references implement the legacy
selector, summary restoration, scope-layout adapter and compatibility parser.
The existing oxc selector deliberately excludes class/context cases accepted
by that selector. Replacing it independently would weaken correctness.
After WP1 removes those callers, delete the compatibility helpers and
`function_catalog/boa.rs` together. No files outside WP2 ownership changed.

Lane-check Test262 paths: `built-ins/Function/prototype/toString`,
`language/statements/function`, `language/expressions/class`, `language/eval-code`.
