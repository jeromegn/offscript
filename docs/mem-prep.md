# Streaming preparation: borrow names and append child requests

Session base: `29ebb7a7`, fast-forwarded from `test262/trunk` before work.
Streaming remains automatic at 64 KiB, with checked whole-file fallback and
`FERROSCRIPT_STREAM_STATS` diagnostics. Unit format/cache identity unchanged.

## Change and cost

`StaticNameSet` now stores borrowed ASCII spellings. Its hash-table keys shrink
from 24-byte `CompactString`s to 16-byte string slices. Immutable source-backed
names need no copy; transient decoded names are copied once, on a union miss,
into a lazily allocated transaction arena. Checked source slices recover the
source lifetime without unsafe code. Neither parser scratch nor catalog-owned
strings can escape through a borrowed temporary. Finalization sorts borrowed
spellings and materializes each output once, without intermediate owned strings.

The existing 2 KiB pair bitmap stays. Its final short-name witnesses use exact
capacity and three bytes each. UTF-16 ordering, empty/control names, escaped
spellings, non-ASCII names and lone surrogates retain the general fallback.
The decoded arena and name table die at preparation completion; no cache, pool,
retained root or host/Wasm crossing is added. Decoded-heavy sources can retain
arena capacity until finalization. Repeated non-ASCII names still allocate
UTF-16 vectors; parser/catalog work and emitted data remain substantial costs.

Statement emission appends child requests directly into the group's vector.
This removes the temporary allocation, copy and free for each statement with
child requests, including direct function declarations. Ordering and failure
publication are unchanged. Group size, AST/packet/scratch bounds are unchanged.

## Correctness

- Streaming parser/catalog/executable/parallel units: **19 passed, 3 ignored**.
- Filtered `tier0-stream`, threshold 2 with encode checking: **18 cases,
  196 interpreter entries, 42 native compilations, zero failures**.
- Independently linked selection at inf: **18 cases, zero regressions**, with
  zero native compilation/promotion below threshold.
- Extended grouped regression covers escaped and raw long ASCII names in both
  insertion orders across parser arena resets, plus observable key ordering.
  The existing oracle compares its complete static-name ABI with whole-file
  preparation; Unicode/surrogate and capture/hoist fixtures also pass.
- Ordinary CLI and padded automatic-streaming CLI runs pass with exact stdout
  and empty stderr, including group size 1 with fresh script caches.
- Ordinary `js_regressions`: **2/2 cases pass**, default and unoptimized.
- Test262: **2,561/2,561 variants pass at both settings**, 1,348 files.
  [Optimized record](../tests/test262-progress/61db3fd738639387b1ca1856fea4822768197d63cce010529c5ccf9873d7847e.json).
- `scripts/agents.py check --path .` and `git diff --check` pass.

The first ordinary-JS **build** hit the 4 GiB build-scope limit, before tests
ran. The one-job retry built the selected test executable; the remaining
unrelated Navier build was stopped. The executable passed under the usual
unit-slot lock and 8 GiB scope. No full corpus, full Test262, checkpoint or
performance gate was run. Queue `language/expressions/object` and
`language/statements/variable`; selections force streaming and threshold 2.

## Measurements

Frozen binaries, hashes, scripts and raw results: `target/mem-prep-profile/`.
Published main binaries were frozen from `52039e5e`; newer trunk changes are
included in both local binaries. Cross-build differences are not attributed to
this patch. Agent builds use crate opt-level 3, thin LTO, 16 codegen units,
no debug assertions/overflow checks, dependencies opt-level 2, JAWSM opt-level 3.
Probe uses system malloc, CLI jemalloc. Measurements hold CPU 15's prescribed
lock; our builds/tests exclude it and its sibling. Cache paths are absolute;
only runtime/engines are warm, script preparation is cold. Preparation counters
exclude runtime compilation; page counters cover the whole process.

Bowser preparation instruction medians, billions (local pair five runs;
name-only/main/off comparisons three):

| Source | Local before | Name-only | Branch | Published main | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: | ---: |
| base | .911194 | .903633 | .902713 | .895687 | 1.587879 |
| TypeScript | 1.382555 | 1.377688 | 1.377227 | 1.351593 | 2.250810 |

Combined local reductions: **8.481M / 0.931% base**, **5.327M / 0.385% TS**.
Name-only isolated pair: **7.580M / 0.832% base**, **4.732M / 0.342% TS**.
Final versus name-only medians differ by **.92M / .46M** in separate batches.
The separate main comparison measures **+0.795% base / +1.893% TS**.
Same-binary streaming off/on: **.874178 -> .902752G (+3.269%) base** and
**1.322638 -> 1.377316G (+4.134%) TS**; both retain the 5% margin.

Base preparation cycles **.515823 -> .515609G**; measured-window wall
**.118616 -> .118274s**. No durable preparation CPU-time gain is established.
Five-run page instructions **1.216873 -> 1.212118G (-0.391%)**; published main
**1.188702G**, QuickJS **1.657058G**. Page cycles **.758472 -> .739394G**.
Ferro page outputs match. Linked Wasm remains **285,282 / 355,904 bytes**.
CLI primary text sections shrink **528 bytes**; rodata shrinks **1,024 bytes**;
data/BSS are unchanged. Whole ELF grows **3,456 bytes (0.004%)**.

Repeated seven-run interleaved memory: least peak MiB / median process faults:

| Source | Local before | Branch |
| --- | ---: | ---: |
| print(0) | 30.50 / 1,762 | 31.57 / 1,722 |
| base | 60.25 / 10,211 | 61.58 / 10,176 |
| TypeScript | 83.49 / 18,489 | 84.22 / 18,043 |

First batch faults: **1,822 -> 1,727**, **10,299 -> 10,131**,
**18,525 -> 18,084**. TypeScript's approximately **440-fault / 2.4%** reduction
repeats. Base stays around 10.2k; its smaller delta changes between harnesses.
RSS deltas are within the known 2–3 MiB host noise; no RSS reduction is claimed.

Repeated seven-run standard head-to-head: wall seconds / least peak MiB /
median process faults (QuickJS from the branch batch):

| Source | Branch | Published main | QuickJS-NG |
| --- | --- | --- | --- |
| print(0) | .015 / 32.0 / 1,743 | .014 / 31.7 / 1,719 | .002 / 3.6 / 260 |
| base | .142 / 61.8 / 10,192 | .142 / 60.8 / 10,214 | .169 / 34.9 / 8,631 |
| TypeScript | .246 / 84.4 / 18,057 | .251 / 83.8 / 18,416 | .257 / 66.2 / 16,664 |
| page | .187 / 66.8 / 11,845 | .183 / 65.3 / 11,710 | .182 / 35.1 / 8,680 |

Initial branch page was **.174s** versus QuickJS **.185s**; timing ordering
flipped on repetition. One initial main batch measured **.523s** base wall.
No durable page wall-time advantage is claimed. Name-only head-to-head receipts
are in `vsq-names/`; that trial used the unchanged before CLI as page control.

## Handoff

Branch is about **7.1M** base instructions above the published main probe.
Isolate build/trunk differences and profile that gap before adding larger
short-name tables or changing bounds.
Valid real-script lexical/other-statement fallbacks remain next. Production
Unicode positions already resolve once; diagnostic replay retains its separate
restriction. Fixed startup also remains relevant: branch head-to-head fault gaps
are **1,561 base** versus **1,483 print(0)**. This is a control comparison, not
call-path attribution. RSS and reliable page wall-time leadership remain open.
