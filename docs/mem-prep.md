# Compact streaming body name indexes

Session base: `da5807df`, merged from `test262/trunk` at session start.
Frozen published-main binaries: `c2a4eaae`. Receipt directory:
`target/mem-prep-stream-cost/`; selected variant: `index-only`.

## Cost and ownership

Every emitted symbolic name probes a body-local index. Previously, streaming
kept an owned `CompactString` key plus its ID in that index, while `Body.names`
already owned the same spelling. Heap-backed spellings allocated twice;
misses also performed separate lookup and insertion. The growing table lived
across all statement groups, overlapping semantic/catalog scratch.

The index now stores only `u32` IDs. Collisions compare exact bytes through
`Body.names`; growth hashes those existing names. Misses use one entry lookup.
Short ASCII comparisons read the packed word without UTF-8 validation. The
body remains the sole spelling owner; no AST or borrowed statement name escapes.
The table and capture bookkeeping drop before completed-body compaction.

IDs and insertion order are unchanged. `Body.names` must remain append-only
while the index is live. Each index belongs to one preparation transaction;
there is no new cache, global root, source copy or retained runtime index.
The serialized body/unit format is unchanged, so no cache identity bump is needed.
Body-owned names, other semantic/catalog indexes and emitted data remain costs.

## Measurements

CPU **14**, prescribed lock held; one compiler/Rayon thread. Builds and tests
excluded CPU 14 and sibling 30. Fixed runtimes/engines warm, script units cold.
Profile: root opt-level 3, thin LTO, 16 CGUs, assertions/overflow checks off;
dependency profile overrides unchanged (`cargo-profile.sh` in the receipt).
Probe uses system malloc; CLI uses jemalloc. Published main is a separate
source/build baseline; only the alternating local pair isolates this patch.

Five alternating preparation pairs, Bowser configuration, instructions in G:

| Source | Local before | Branch | Published main | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| base | 0.880327 | 0.880995 | 0.867661 | 1.587880 |
| TypeScript | 1.297588 | 1.297182 | 1.274482 | 2.250810 |

Local instruction effect: **+0.076% base /
-0.031% TS**. Three fresh main-paired runs put
branch at 0.881049 / 1.297135G:
**+1.54% /
+1.78%** versus published main.
The remaining preparation instruction gap is not closed.

Preparation-window faults: **7,188 -> 7,083 base**,
**11,123 -> 11,155 TS**. Base stream-pass faults fall **3,146 -> 3,019**.
Total-window cycles: **483.001 -> 483.271M / 788.888 -> 783.161M**;
seconds: **.110656 -> .110402 / .179172 -> .178338**. These do not establish a
causal wall-time win. Linked Wasm remains **285,282 / 355,904 bytes**;
diagnostics confirm identical one-pass streaming statistics, no fallback.

Seven-run `tools/vs-quickjs.py`: median wall seconds / least peak MiB /
median process faults. QuickJS preparation is compile-only. Wall batches are
sequential; compare their absolute values without attributing timing changes.

| Workload | Branch before | Branch | Published main | QuickJS-NG |
| --- | --- | --- | --- | --- |
| print(0) | 0.011 / 29.0 / 1692 | 0.009 / 31.0 / 1612 | 0.009 / 29.0 / 1619 | 0.002 / 3.5 / 260 |
| base | 0.114 / 58.3 / 10074 | 0.117 / 59.0 / 10055 | 0.110 / 58.8 / 10088 | 0.144 / 35.0 / 8631 |
| TypeScript | 0.178 / 80.4 / 17384 | 0.175 / 80.3 / 17248 | 0.173 / 81.2 / 17586 | 0.214 / 66.2 / 16665 |
| page | 0.139 / 66.3 / 11724 | 0.137 / 66.1 / 11588 | 0.150 / 64.1 / 11533 | 0.154 / 35.2 / 8679 |

Nine alternating whole-process RSS runs, least MiB / median minor faults:

| Source | Before | Branch |
| --- | ---: | ---: |
| base | 58.83 / 10,093 | 60.28 / 10,069 |
| TypeScript | 80.62 / 17,373 | 81.26 / 17,276 |

**No resident-memory reduction is demonstrated.** Base process-fault saving is
small (19 in head-to-head, 24 interleaved). TS saves **136 / 97** faults in the
two batches; page saves **136**. The RSS and fault gaps to QuickJS remain.
Small-process RSS differences are within the host's known noise.

Five-run page instructions: **1.180535 -> 1.181307G (+0.065%)**;
main **1.156575G**, QuickJS **1.658278G**. Page outputs match across Ferro binaries.
Page perf-window faults: **11,045 -> 10,908**. Native ELF `.text` changes
**-896 / -29,632 bytes** (probe/CLI),
`.rodata` **+768 / +768**;
files **+16,552 / +17,608 bytes**. Fixed native code, temporary
index storage and resident process peaks are separate measurements.

A fixed-size short-comparison variant produced no material instruction benefit
and increased native code; it was discarded. Its receipts and frozen binaries
remain alongside the selected `*-index-only` receipts. `selected-variant.json`
and `binaries.sha256.index-only` identify the final measured/tested artifacts.

## Correctness and handoff

- Streaming unit tests: **3 passed**, including the whole-file catalog/name oracle.
- Filtered `tier0-stream`, encode-checked at 2: **26 cases**, **288 interpreter
  entries / 64 compilations / zero failures**.
- Independently linked name-index fixture at `inf`: **2 cases, zero regressions**;
  no-native-compilation-below-threshold assertions pass.
- One-statement groups, encode-checked at 2: **2 cases, zero failures**.
- Ordinary name-index regression: **2/2 passed**, default and unoptimized.
- Cold automatic streaming, groups **128 and 1**: exact stdout, empty stderr;
  opt-in diagnostics confirm **lists=2 / functions=4 / fallback=none**.
- Test262 selections below: **42/42 variants, 21 files, at both settings**,
  forced root streaming and threshold 2, using the frozen selected CLI.
  [Optimized record](../tests/test262-progress/613f7268890235cb08f857c643eb725ad935d9832334a1eb327d771c25fdf317.json).

The extended regression covers table growth, decoded aliases, Unicode, empty
and embedded-NUL keys, seven/eight-byte boundaries, hoists and property order.
An initially misplaced filter launched an unfiltered lib run; it was stopped
and all intended focused checks reran. No completed checkpoint gate is claimed.
The LTO ordinary-test build hit its 4 GiB scope twice with four jobs; one job
succeeded. Build-memory incidents are excluded from runtime memory results.

Integrator selections: `language/expressions/property-accessors` and
`annexB/language/function-code/block-decl-var`.

Next: close the measured main-instruction gap and refresh fault attribution
before a larger memory change. Preserve the append-only body-name contract.
