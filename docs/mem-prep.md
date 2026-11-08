# Streaming linker name index

Session base: `058a02f0`, fast-forwarded from `test262/trunk` before work.

## Change and cost

Streaming imports each fragment name into a transaction-wide catalog. The old
index owned a second `CompactString` for each distinct spelling, duplicating
long-name allocations and storing a 32-byte `(CompactString, u32)` bucket.
The linker now uses `hashbrown::HashTable<u32>` over the catalog's existing
immutable spellings: 4 payload bytes per bucket plus control metadata.
Entry lookup hashes a name once and compares complete spellings for collisions.
Name IDs still follow first appearance, independent of hash-table iteration.

Finalization resolves global declaration IDs first, then releases the name
index and fragment ID-remapping buffers before allocating final capture lists.
The index lives only for preparation; there is no cache, new source copy,
unit-format change, or host/Wasm crossing. `FERROSCRIPT_STREAM_STATS=1` reports
name count and the index's actual allocation size. Streaming stays automatic
at 64 KiB with the existing checked fallback.

The new regression exercises index growth, cross-group captures, hoists, long
names, escaped/raw Unicode binding aliases and supplementary property names.
It also joins the streamed versus whole-file catalog/static-name oracle.

## Validation

- Focused streaming executable/catalog/early-error unit tests: **3 passed**.
  The new fixture passes the whole-file catalog/static-name oracle.
- Filtered `tier0-stream` encode-checked corpus at threshold 2: **22 cases,
  242 interpreter entries, 52 native compilations, zero failures**.
- Filtered independently linked corpus at `inf`: **22 cases, zero regressions**;
  its no-compilation-below-threshold assertions pass.
- One-statement groups, encode-checked at 2: **22 cases, 242 interpreter
  entries, 6 native compilations, zero failures**.
- Cold padded automatic CLI runs pass at group sizes 128 and 1, with exact
  stdout and empty default stderr. Diagnostic run: **lists=2, fallback=none**.
- Test262 `language/identifiers` and `language/statements/variable`: **844/844
  variants, 446 files, at both settings**, forced streaming and threshold 2.
  Both candidate reports hash-match the measured CLI. Baseline also passes all
  844 variants at both settings.
  [Optimized record](../tests/test262-progress/d0f4d4835d399873f8e3674d09a2df24c4ff93892ceb3f56cf7a366176e5510c.json).
- Ordinary `js_regressions`: **2/2 pass**, default and unoptimized. The selected
  executable built through `agent-cargo.sh` and ran under a unit-slot lock and
  8 GiB scope. Unrelated binary links were stopped after it completed.
- `scripts/agents.py check --path .` and `git diff --check` pass.
- No checkpoint gate, full corpus, full library suite or full Test262 was run.

## Measurements

Raw logs and frozen local-before, candidate and published-main binaries are
under `target/mem-prep-fallback/`. Published main is `52039e5e`; only the local
pair isolates this change. CPU 14's prescribed lock is held; builds and tests
exclude CPU 14 and sibling 30. Probe uses system malloc; CLI uses jemalloc.
Preparation windows exclude runtime compilation. Whole-process RSS/faults
include runtime setup and source loading. Runtime/engines are warm, scripts cold.

Bowser preparation instructions, billions (local pair five runs; main three):

| Source | Local before | Branch | Published main | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| base | .897139 | .894026 | .895578 | 1.587879 |
| TypeScript | 1.371661 | 1.365539 | 1.351680 | 2.250810 |

Local reductions: **3.113M / 0.347% base**, **6.122M / 0.446% TypeScript**.
Compared with published main: **-0.179% base / +1.034% TypeScript** (separate
batch). The remaining TypeScript cross-trunk gap predates this patch.
Preparation-window faults fall **7,135 -> 7,057 base**, **12,009 -> 11,747 TS**;
cycles **501.591 -> 498.507M**, **912.464 -> 893.860M**. Measured preparation
windows are **.115903 -> .115649s base**, **.211238 -> .205567s TS**.

Actual name-index allocations: **40,976 bytes / 6,712 names base** and
**163,856 bytes / 19,244 names TypeScript**. At equivalent bucket counts the
old 32-byte payload requires 270,352 / 1,081,360 bytes including controls:
**229,376 / 917,504 fewer index bytes**, plus removed long-spelling heap copies.
These are temporary allocation/capacity savings, not resident-memory savings.

Seven-run head-to-head: wall seconds / least peak MiB / median process faults.
QuickJS values come from the branch batch.

| Source | Branch | Local before | Published main | QuickJS-NG |
| --- | --- | --- | --- | --- |
| print(0) | .013 / 33.2 / 1,688 | .016 / 33.1 / 1,695 | .014 / 32.1 / 1,738 | .002 / 3.5 / 258 |
| base | .136 / 62.9 / 10,160 | .141 / 62.8 / 10,144 | .146 / 54.5 / 10,307 | .161 / 35.0 / 8,631 |
| TypeScript | .202 / 85.1 / 17,789 | .241 / 85.3 / 18,018 | .242 / 82.0 / 18,471 | .228 / 66.2 / 16,665 |
| page | .160 / 65.8 / 11,864 | .187 / 66.6 / 11,766 | .176 / 65.6 / 11,710 | .173 / 35.0 / 8,679 |

Interleaved RSS repeats (7 then 9 runs): median peak MiB / median faults.

| Source | Before 1 | Branch 1 | Before 2 | Branch 2 |
| --- | --- | --- | --- | --- |
| print(0) | 29.48 / 1,768 | 32.88 / 1,726 | 31.80 / 1,718 | 32.47 / 1,708 |
| base | 59.73 / 10,172 | 62.38 / 10,212 | 61.81 / 10,150 | 62.39 / 10,209 |
| TypeScript | 82.01 / 18,084 | 84.75 / 17,838 | 84.23 / 18,086 | 85.22 / 17,823 |

TypeScript's approximately **230-260-fault reduction repeats**. Base total
process faults rise approximately **16-60** despite its lower preparation-window
faults. No RSS reduction is claimed. The small-process RSS shift changes from
3.4 to .7 MiB between batches; RSS remains noisy, including the main result.

Five-run page instructions: **1.202667 -> 1.198145G (-0.376%)**; main
**1.188859G**, QuickJS **1.657105G**. Cycles **653.093 -> 642.757M**.
A 14-run alternating page repeat gives **.185361 -> .186478s**; main
**.197378s**, QuickJS **.192218s**. Page faults in that repeat are
**11,850 -> 11,876**. Standard batch wall gains do not survive this control;
no durable wall-time gain is claimed. Ferro page outputs match.
Linked Wasm remains **285,282 / 355,904 bytes** for base/TS.

Fixed code cost increases: probe ELF section totals grow **483,276 bytes**
(text +91,392; rodata +371,072). CLI section totals grow **372,752 bytes**
(text including startup +6,832; rodata +362,880); CLI file grows **341,144 bytes
(.390%)**. These are compiled-artifact deltas, separate from temporary table
savings. They limit any resident-memory claim and need watching in integration.

## Remaining costs and next step

The available real-script preparation scan now streams the YouTube versions,
TypeScript, Vue, React DOM and ECharts 4.5.0 without fallback. No cross-statement
lexical-redeclaration fallback reproduced. The two Three.js module inputs still
fall back on module exports (`other statement`); the Unicode replay rejection
is confined to diagnostic replay and no longer blocks production streaming.
The ECharts 4.5.1 input is a 50-byte failed-download placeholder, so it is not
a valid coverage case. Next profile the current streaming path's summary
materialization and static-name union, and investigate code/rodata growth before
claiming a base/page resident-memory win. Capture rebuilding and placement also
retain temporary copies. The remaining RSS and fixed-startup gaps versus
QuickJS are open; this patch provides instruction and TypeScript fault savings.
