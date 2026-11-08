# Streaming preparation: reuse group emission scratch

Session base: `af30e190`, fast-forwarded from `test262/trunk` before work.
Streaming stays automatic at 64 KiB; checked fallbacks and opt-in diagnostics
are unchanged. No unit-format or cache-identity change.

## Change and cost

`ListEmitter` now emits an entire parser group with one `Emitter`. Previously
it initialized emitter state and moved the growing `Body` twice for every
ordinary statement, despite already having a bounded group. Scratch maps and
vectors now reuse their capacity within that group. Bindings, scope bindings,
catch names, declaration markers, temporary registers and tail-call tracking
reset after every statement. Branch/cleanup/environment guards still run per
statement. Creator order and class-ID remapping are preserved.

The parser's default 128-statement limit and 128 KiB AST flush threshold are
unchanged. An oversized statement can exceed that threshold and ends its group;
scratch dies with the group.
There is no new cache, retained AST root, source copy or host/Wasm crossing.
Name tables, emitted code, catalog linking and parser work remain substantial.

## Correctness

- Focused streaming parser/catalog/executable/parallel tests: **19 passed,
  3 ignored**. The new fixture joins the whole-file catalog/static-name oracle.
- New regression covers lexical and loop captures, catch/finally cleanup,
  labelled abrupt completion, hoists, classes and root environments.
- Padded automatic CLI runs pass with exact stdout and empty stderr at default
  and one-statement group sizes. Diagnostic run: **lists=2, fallback=none**.
- Encode-checked filtered `tier0-stream` corpus at threshold 2: **20 cases,
  232 interpreter entries, 50 native compilations, zero failures**.
- Independently linked filtered corpus at `inf`: **20 cases, zero regressions**,
  with no native compilation or promotion below the threshold.
- One-statement groups, encode-checked at 2: **20 cases, 232 interpreter
  entries, 6 native compilations, zero failures**.
- Ordinary `js_regressions`: **2/2 cases pass**, default and unoptimized.
- Test262 forced-streaming selection: **426/428 variants pass at both settings**,
  222 files. Both failures are strict/sloppy `try/completion-values.js`, returning
  39 where undefined is expected. Frozen pre-change CLI reproduces both exact
  outcomes at both settings: **zero new failures**.
  [Optimized record](../tests/test262-progress/f796777043c2aa60aafb56e18f5f96c98822c3931ea44558ebbf539b069f64a9.json).
- `scripts/agents.py check --path .` and `git diff --check` pass.

The selected JS executable was built with `agent-cargo.sh`; unrelated Navier
and profiling-bin links were stopped after it completed. It passed under the
usual unit-slot lock and 8 GiB scope. Test262's CLI hash matches the measured CLI.

No full corpus, full Test262, checkpoint or performance gate was run.
Queue `language/statements/block` and `language/statements/try` for lane-check.

## Measurements

Frozen binaries, scripts, hashes and raw results: `target/mem-prep-session/`.
Local before/after both include current trunk. Published main binaries were
frozen from `52039e5e`; cross-trunk differences are not attributed to this patch.
Build: crate opt-level 3, thin LTO, 16 codegen units, no debug assertions or
overflow checks; dependencies opt-level 2, JAWSM opt-level 3. Probe uses system
malloc; CLI uses jemalloc. Measurements hold CPU 15's prescribed lock, and our
build/test CPU set excludes 15 and its sibling. Engines/runtime are warm,
script preparation is cold. Preparation counters exclude runtime compilation;
page counters cover the whole process.

Bowser preparation instruction medians in billions (local pair five runs;
published-main and streaming-off comparisons three):

| Source | Local before | Branch | Published main | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| base | .897706 | .893537 | .895874 | 1.587880 |
| TypeScript | 1.367160 | 1.365831 | 1.351669 | 2.250811 |

Local reductions: **4.170M / 0.465% base**, **1.329M / 0.097% TypeScript**.
Separate main comparison: **-0.269% base / +1.051% TypeScript**. Base reaches
published main's instruction count while retaining streaming's fault reduction.
Diagnostic base run: **6,992 statements, 2 lists, fallback=none**.
Same binary off/on: **.867501 -> .893538G (+3.001%) base** and
**1.312952 -> 1.365848G (+4.029%) TypeScript**; both remain below 5% overhead.

Local measured preparation windows: base **.103114 -> .101997s**, cycles
**.468833 -> .464742G**; TypeScript **.170552 -> .172447s**, cycles
**.768108 -> .776263G**. The separate main batch was noisy. No durable
preparation CPU or wall-time improvement is claimed.

Five-run page instructions: **1.204299 -> 1.199757G (-0.377%)**; published
main **1.188716G**, QuickJS **1.656930G**. Page cycles **.666355 -> .647243G**.
Ferro page outputs match. Linked Wasm stays **285,282 / 355,904 bytes**.
CLI text sections grow **8,400 bytes (0.018%)**, rodata shrinks **256 bytes**,
and data/BSS are unchanged; whole ELF grows **1,400 bytes (0.002%)**.

Seven-run standard head-to-head: wall seconds / least peak MiB / median
process faults (QuickJS from the branch batch):

| Source | Branch | Local before | Published main | QuickJS-NG |
| --- | --- | --- | --- | --- |
| print(0) | .014 / 32.1 / 1,757 | .014 / 30.4 / 1,798 | .014 / 32.5 / 1,684 | .002 / 3.5 / 258 |
| base | .139 / 62.0 / 10,187 | .138 / 58.6 / 10,247 | .142 / 61.7 / 10,193 | .164 / 35.0 / 8,631 |
| TypeScript | .234 / 84.6 / 18,060 | .234 / 82.1 / 18,179 | .227 / 85.5 / 18,379 | .244 / 66.2 / 16,666 |
| page | .178 / 68.4 / 11,793 | .173 / 67.3 / 11,838 | .167 / 65.6 / 11,699 | .178 / 35.1 / 8,678 |

A 14-run alternating local page repeat measured **.155865 -> .147388s**;
main **.148996s**, QuickJS **.162214s**. This reverses the initial ordering;
no durable page wall-time advantage is claimed.

Two seven-run interleaved RSS batches, least peak MiB / median process faults:

| Source | Before 1 | Branch 1 | Before 2 | Branch 2 |
| --- | --- | --- | --- | --- |
| print(0) | 31.50 / 1,786 | 30.32 / 1,802 | 31.58 / 1,783 | 31.67 / 1,747 |
| base.js | 61.40 / 10,230 | 60.12 / 10,190 | 61.58 / 10,234 | 61.04 / 10,188 |
| typescript.js | 83.58 / 18,102 | 82.20 / 18,130 | 84.16 / 18,093 | 83.98 / 18,048 |

Local RSS changes are within the known 2–3 MiB host noise; no RSS reduction is
claimed. Base's approximately 40-fault reduction repeats; TypeScript's smaller
fault delta changes sign. An interrupted repeat using relative cache paths
recompiled runtimes; its `rss-invalid-relative-cache.log` is excluded.

## Handoff

Base preparation instructions are now slightly below published main. Do not
attribute TypeScript's remaining cross-trunk instruction gap to this patch.
Next: investigate the existing forced-streaming try-completion failure, then
valid real-script lexical/other-statement fallbacks and allocation/fault
attribution. Base remains around 10.2k faults versus QuickJS's 8.6k, while the
small-process fault gap is similar in size (1,499 versus 1,556 faults). This
is a control comparison, not call-path attribution. RSS and reliable
page wall-time leadership remain open.
