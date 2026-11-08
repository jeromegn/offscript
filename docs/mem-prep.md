# Compact streaming capture finalization

Session base: `6a12772d`, fast-forwarded from `test262/trunk` before work.

## Change and cost

Streaming imports each statement group's captures, then resolves free names
against the completed declaration summaries. Previously, context keys occupied
24 bytes each, origin-list bookkeeping used 8 bytes per ordinary capture, and
finalization sorted context tuples before building and sorting another capture
vector. Both full capture vectors were live during that last pass.

Context keys now use three 32-bit fields (12 bytes, compile-time checked), with
the same checked optional-scope encoding as `Capture`. Origin-list entries use
32 bits, matching catalog IDs. Ordinary
captures resolve, sort and compact in their existing allocation. Context keys
resolve and filter first, then sort/deduplicate only the final captures. Growth
for the context tail reserves its raw input bound exactly.

The import path appends non-context functions and disjoint capture ranges in
function-ID order. Compaction writes no farther than the current input cursor.
Context ranges follow ordinary ranges physically; consumers use each function's
explicit range. Function IDs, per-function capture ordering and scope/name
resolution remain unchanged. The catalog is preparation-only; the unit format
and lazy-cache identity do not change. No new cache or source copy is retained.
All keys, origins and pending buffers belong to one preparation transaction.

Remaining costs include per-capture lookups and sorting, per-context pending
capacity, the existing name union, and emitted descriptor/data copies. Existing
ordinary-capture spare capacity can survive compaction until emission finishes;
lower allocation traffic alone does not establish a lower resident peak.

## Measurements

Receipts and frozen binaries: `target/mem-prep-captures/`, with SHA-256 receipts.
Agent `test262` builds: root opt-level 3, thin LTO, 16 CGUs, assertions and
overflow checks off; wrapper snapshot: `cargo-profile.sh` in the receipt directory.
Dependency overrides remain those of that profile. Probe uses system malloc, CLI
jemalloc. Published main is a separate source/build baseline.
CPU **14**, prescribed lock held, one compiler/Rayon thread. Our builds and tests
exclude 14 and sibling 30. Other host lanes remain active. Runtime/engine caches
are warm and script units cold. Published-main binaries were frozen before work;
the local before/after pair isolates this patch.

Bowser preparation instructions, billions: five alternating local pairs, three
published-main pairs. QuickJS-NG is compile-only.

| Source | Local before | Branch | Published main | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| base | .885872 | .880485 | .866610 | 1.587878 |
| TypeScript | 1.302070 | 1.297667 | 1.314239 | 2.250811 |

Causal saving: **5.388M / 0.608% base**, **4.402M / 0.338% TypeScript**.
The separate main-paired batch measures branch .880336 / 1.297639G:
**+1.58% base / -1.26% TypeScript** against published main. Base still needs
work against that published baseline. A preliminary three-pair batch reproduces
both local instruction reductions. Linked Wasm stays **285,282 / 355,904 bytes**.

Preparation-window faults: **7,155 -> 7,074 base**, **11,547 -> 11,198 TS**.
Cycles: **496.732 -> 490.889M**, **846.859 -> 852.177M**. Window seconds:
**.115250 -> .114299**, **.196156 -> .196854**. Lower instructions do not establish
a causal wall-time improvement for both workloads.

Seven-run `tools/vs-quickjs.py`: median wall seconds / least peak MiB / median
process faults. QuickJS values come from the branch batch; wall batches run
sequentially. These are whole-process values, including startup and source I/O.

| Source | Branch | Local before | Published main | QuickJS-NG |
| --- | --- | --- | --- | --- |
| print(0) | .014 / 31.9 / 1,637 | .017 / 31.7 / 1,623 | .012 / 31.6 / 1,566 | .002 / 3.5 / 261 |
| base | .139 / 61.0 / 10,125 | .138 / 58.4 / 10,066 | .133 / 61.0 / 9,970 | .169 / 34.9 / 8,631 |
| TypeScript | .227 / 82.5 / 17,369 | .221 / 83.2 / 17,651 | .226 / 83.9 / 17,623 | .253 / 66.2 / 16,666 |
| page | .168 / 63.9 / 11,737 | .180 / 67.0 / 11,676 | .176 / 66.5 / 11,563 | .180 / 35.1 / 8,680 |

Nine alternating whole-process RSS runs, least peak MiB / median faults:

| Source | Before | Branch |
| --- | ---: | ---: |
| print(0) | 29.22 / 1,707 | 29.87 / 1,697 |
| base | 58.83 / 10,124 | 59.28 / 10,187 |
| TypeScript | 81.30 / 17,624 | 80.91 / 17,382 |

**No peak-RSS reduction is claimed.** Base process faults rise **63**, despite
its lower preparation-window count; TS drops **242**. Head-to-head gives +59 /
-282 respectively. Small-process peak changes are within the host's known noise.
The resident-memory and process-fault gaps to QuickJS remain.

Five-run page instructions: **1.186163 -> 1.180504G (-0.48%)**, published main
**1.153090G**, QuickJS **1.657265G**. Cycles rise **661.237 -> 669.912M**; page
outputs match. The separate wall batch does not isolate a causal timing win.

Fixed native cost: ELF `.text` **+15,296 / +71,360 bytes** (probe/CLI), `.rodata`
**+1,408 / +512**, executable files **+36,928 / +47,104** (about **0.06%**).
These layout/artifact figures are separate from live buffers and resident peaks.

## Correctness and handoff

- Streaming unit tests: **3 passed**, including the whole-file capture/name oracle.
- Filtered `tier0-stream`, encode-checked at threshold 2: **26 cases**,
  **288 interpreter entries / 64 compilations / zero failures**.
- New fixture independently linked at `inf`: **2 cases, zero regressions**;
  no-native-compilation-below-threshold assertions pass.
- One-statement groups, encode-checked at 2: **2 cases, 38 entries, zero failures**.
- Test262 selections below: **783/783 variants, 451 files, at both settings**,
  forced root streaming and threshold 2. Recorded shipping binary matches the
  measured CLI SHA-256. [Optimized record](../tests/test262-progress/acc312cdb359329c7da31745136e0e99e5b770e21dc5e04972ecf4e8164d03bf.json).
- Ordinary `js_regressions`: **2/2 passed**, default and unoptimized.
- Cold padded automatic CLI executions pass with groups **128 and 1**, exact
  stdout and empty default stderr. Diagnostics confirm **lists=2 / functions=18 /
  fallback=none**; an early cold group-1 run also passed.
- `scripts/agents.py check --path .` and staged whitespace checks pass.
- No checkpoint gate, full corpus, full library suite or full Test262 run.

The new regression covers repeated free names, forward declarations, block and
parameter shadowing, sibling contexts, nested arrows, hoists and mutation. It
also joins the whole-file capture/name oracle. The in-place path relies on the
append-order contract in `Linker::import`; preserve it when changing the linker.
No new fallback is introduced. Streaming remains automatic at 64 KiB, with
opt-in diagnostics and the existing checked whole-file fallback.

Integrator Test262 selections: `language/statements/function` and
`annexB/language/function-code/block-decl-var`.

Next: refresh fault attribution on the resulting default streaming path before
choosing a larger memory change. Startup/runtime and final descriptor/data
storage remain separate costs from the capture bookkeeping removed here.
