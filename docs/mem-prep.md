# Compact mixed streaming name prefixes

Session base: `8afaebb7`, merged from `test262/trunk` before work.

## Change and cost

Streaming previously converted each Unicode spelling to UTF-16 before unioning
it. A single Unicode name also made finalization allocate a UTF-16 buffer for
**every** ASCII spelling. TypeScript pays this cost for many short names.

The transaction now unions valid Unicode spellings as borrowed UTF-8, copying
only decoded misses into its existing arena. Finalization converts each distinct
Unicode spelling once, sorts ASCII and UTF-16 separately, and merges both into
one compact prefix. Short ASCII stays inline; long ASCII and exact UTF-16,
including lone surrogates, use owned buffers. The ASCII-only prefix retains its
previous fast path. UTF-16 ordering and the static-name ABI are preserved.

The existing 24-byte `StaticName` handles both kinds of spelling. `StaticNames`
keeps its previous two-variant, one-vector layout. The additional Unicode set
allocates buckets on its first insertion; its keys borrow text.
All lookup buckets and decoded text belong to one preparation transaction and
are released afterward. This adds no persistent cache or source copy. Buffers
transfer into the compact prefix; boxing can shrink excess UTF-16 capacity.
Decoded UTF-8 arena contents can overlap the final UTF-16 buffers until this
transaction ends.

## Measurements

Final results: `target/mem-prep-static/quiet/`; frozen before, branch and published
main binaries: its parent directory, with SHA-256 receipts. Builds use the
agent wrapper with release-equivalent profile overrides. The probe uses system
malloc; the CLI uses jemalloc. CPU **15**, its prescribed lock held, one compiler
and Rayon thread; our builds/tests exclude CPU 15 and sibling 31.

CPU 14 trials were repeated on 15 after an unrelated `inline-compare` process
shared 14 despite its lock. A relative-cache-path control was discarded; final
work/cache paths are absolute. Runtime/engine caches are warm, script units cold.
Preparation counters exclude runtime compilation and source I/O. RSS and process
faults include startup, source loading and setup.

Bowser preparation instructions, billions: five alternating local pairs;
published-main comparison three pairs. QuickJS-NG is compile-only.

| Source | Local before | Branch | Published main | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| base | .886203 | .886226 | .895515 | 1.587879 |
| TypeScript | 1.342964 | 1.303830 | 1.351682 | 2.250810 |

Causal TypeScript saving: **39.134M instructions / 2.914%**. Base is unchanged
(**+22,663 / +0.003%**). In the separate main-paired batch the branch measures
.886170 / 1.303617G: **-1.04% base / -3.56% TypeScript** versus published main;
only the local pair isolates this patch; main also includes other source/build
differences.

Preparation-window faults: **7,200 -> 7,161 base**, **11,763 -> 11,622 TS**.
Cycles: **512.399 -> 507.783M**, **883.518 -> 858.587M**. Window seconds:
**.117535 -> .116648**, **.203928 -> .199604**. Alternating TS process user+sys
CPU falls **233.997 -> 221.920 ms**. Linked Wasm remains exactly
**285,282 / 355,904 bytes** for base/TS.

Seven-run head-to-head, median wall seconds / least peak MiB / median process
faults. QuickJS values are from the branch batch; wall batches are sequential.

| Source | Branch | Local before | Published main | QuickJS-NG |
| --- | --- | --- | --- | --- |
| print(0) | .014 / 32.3 / 1,703 | .014 / 33.0 / 1,636 | .015 / 29.1 / 1,794 | .002 / 3.5 / 259 |
| base | .138 / 57.1 / 10,111 | .149 / 60.4 / 10,076 | .136 / 57.9 / 10,297 | .165 / 34.9 / 8,632 |
| TypeScript | .220 / 81.8 / 17,664 | .231 / 81.8 / 17,780 | .238 / 81.2 / 18,496 | .246 / 66.2 / 16,665 |
| page | .174 / 67.2 / 11,779 | .170 / 67.3 / 11,780 | .183 / 65.7 / 11,718 | .181 / 35.1 / 8,681 |

Nine alternating whole-process RSS runs, least peak MiB / median faults:

| Source | Before | Branch |
| --- | ---: | ---: |
| print(0) | 32.99 / 1,649 | 32.93 / 1,649 |
| base | 62.70 / 9,998 | 62.66 / 10,153 |
| TypeScript | 84.92 / 17,718 | 84.62 / 17,643 |

**No RSS reduction is claimed.** Base process faults increase **155** in this
batch despite its lower preparation-window count; TS drops **75**. The seven-run
batch gives +35 / -116 respectively. A byte-identical-copy control gives base
+46 faults and +.086 MiB, with print +.20 MiB / -21 faults. The memory gap to
QuickJS remains; fewer name allocations do not imply lower peak RSS.

Five-run page process instructions: **1.185554 -> 1.185539G** (unchanged);
main **1.188709G**, QuickJS **1.658069G**. Page outputs match the local reference.
There is no measured causal page wall-time improvement.

Native fixed cost: probe text **+2,368 bytes**, CLI text **-1,792**; rodata
**-256** each; executable files **-31,464 / -36,328 bytes**. ELF section totals
change by **+4,140 / +36 bytes**. These are artifact/layout figures, separate
from live name buffers or resident memory.

## Correctness and handoff

- Streaming unit tests: **3 passed**, including whole-file capture/name oracle.
- Filtered `tier0-stream` encode-checked corpus, threshold 2: **24 cases**,
  **250 interpreter entries / 54 compilations / zero failures**.
- New fixture independently linked at `inf`: **2 cases, zero regressions**;
  no-native-compilation-below-threshold assertions pass.
- One-statement groups, encode-checked at 2: **2 cases, 8 entries, zero failures**.
- Test262 `language/identifiers` and `language/literals/string`: **663/663
  variants, 341 files, at both settings**, forced streaming and threshold 2.
  The recorded binary hash matches the measured CLI.
  [Optimized record](../tests/test262-progress/94c51640ddf22517bd31734c1ae8511ae726d1f03725d24e9ce1173adc0cba75.json).
- Ordinary `js_regressions`: **2/2 passed**, default and unoptimized.
- Cold padded automatic CLI runs: **group sizes 128 and 1 pass**, exact stdout
  and empty default stderr; the diagnostic run confirms **lists=2, fallback=none**.
- `scripts/agents.py check --path .` and staged whitespace checks pass.
- No checkpoint gate, full corpus, full library suite or full Test262 run.

The regression covers Unicode/ASCII interleaving, exact lone surrogates,
supplementary pairs, escaped aliases, long names, capture mutation, reflection,
property enumeration and deletion/reinsertion. Streaming remains automatic at
64 KiB with the checked fallback and opt-in diagnostics.

Remaining costs: UTF-16 buffers for long/Unicode names, copies of decoded
spellings, statement-local lone-surrogate buffers, capture reconstruction and
parser summaries. The inherited module-export `other statement` fallback remains
a conformance target. Refresh peak/fault attribution before a larger retention
change: this patch saves TypeScript CPU work, while measured base/page
instructions and resident memory stay essentially flat.
