# Streaming preparation: short names and bounded groups

Session base: `bb5f8b54`, fast-forwarded from `test262/trunk` before work.
Streaming remains automatic at 64 KiB, with checked whole-file fallback and
`FERROSCRIPT_STREAM_STATS` diagnostics. Unit format/cache identity unchanged.

## Change and cost

`StaticNameSet` unions two-byte ASCII names in a fixed 128-by-128 bit matrix,
extending its one-byte bitmap. Repeated minified names avoid hashing and owned
keys. Finalization materializes each short name once without reinserting it in
the hash set. Longer spellings retain the existing set; non-ASCII and lone
UTF-16 surrogates keep exact code-unit ordering. The wide path consumes the
same iterator without an extra ASCII vector. The bitmap adds a fixed 2 KiB
per preparation transaction; no cache or retained root is introduced.

Production requests 128 statements per group instead of 32; explicit tuning
permits up to 256. The 128 KiB live-AST soft bound, single oversized statement
behavior, and 2 MiB scratch/packet/arena retirement limits remain unchanged.
Groups amortize semantic/catalog setup; syntax dies after its callback.

Remaining costs include lexing, longer/non-ASCII name union, sparse semantics,
capture linking, emitted catalogs/data, and fixed runtime/code memory.
Repeated non-ASCII names still allocate temporary UTF-16 vectors.

## Correctness

- Streaming parser/catalog/executable/parallel units: **19 passed, 3 ignored**.
- Filtered `tier0-stream` corpus, threshold 2 with encode checking:
  **18 cases, 196 interpreter entries, 42 native compilations, zero failures**.
- Independent linking at inf: **18 cases, zero regressions**, including the
  assertion against native compilation below the threshold.
- Both changed JS fixtures pass through the ordinary CLI, with exact stdout
  and empty stderr. A padded automatic-streaming fixture also passes through
  both frozen CLIs using the same cache directory (both prepared their groups).
- Test262: **2,561/2,561 variants pass at both optimization settings**, 1,348
  files. [Optimized record](../tests/test262-progress/941e78580f1289ebcf6afec97ac00bc78000875734c2b070da61dc247928e261.json).
- `scripts/agents.py check --path .` and `git diff --check` pass.

The new JS regression checks forward/duplicate function hoists, execution order
and mutable captures across group boundaries. The existing catalog oracle
compares its captures/descriptors/static-name ABI with whole-file preparation.
Object checks cover empty names, ASCII pair endpoints, two-byte UTF-8, lone
surrogates and observable property order.

Queue `language/expressions/object` and `language/statements/variable`.
Test262 explicitly used `FERROSCRIPT_TIER_THRESHOLD=2` and
`FERROSCRIPT_STREAM_SCOPE_BODIES=''`. No full corpus, full Test262, checkpoint
or performance gate was run; those remain the integrator's checks.

## Measurements

Frozen binaries, commands, SHA-256s and raw receipts: `target/mem-prep-link/`.
`cargo.sh`: agent test262 profile, crate opt-level 3, thin LTO, 16 codegen units,
no debug assertions/overflow checks, JAWSM opt-level 3; other package overrides
remain. Local before/after isolates this patch. Published main probes were
frozen from `72d20271`; cross-build differences are not attributed to this patch.
Scripts held CPU 15's prescribed lock (initial on/off baseline: CPU 14).
Builds/tests excluded both cores and their siblings. Absolute cache paths seed
fixed runtime/engines only; script preparation is cold. Probe uses system malloc;
CLI uses jemalloc. Preparation counters exclude runtime compilation.

Bowser preparation instruction medians, billions (local pair: five runs;
main/QuickJS: three runs):

| Source | Local before | Branch | Local change | Published main | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: | ---: |
| base | .912904 | .907653 | -0.575% | .901524 | 1.587879 |
| TypeScript | 1.375958 | 1.376422 | +0.034% | 1.355449 | 2.250811 |

Isolated name bitmap, group 32: base **.912902 -> .908509G (-0.481%)**;
TypeScript **1.375925 -> 1.377444G (+0.110%)**. Same-binary group sweep:
base at 32/64/128/256 = **.908564/.907984/.907644/.907440G**;
TypeScript = **1.377518/1.376457/1.376382/1.376385G**.
128 is the selected knee. Base peak AST stays **367,784 bytes**; peak fragment
catalog increases **102,320 -> 122,992 bytes**. Bounds do not change.

Same-build off/on, three runs: base **.871268 -> .907550G (+4.164%)**;
TypeScript **1.317300 -> 1.376436G (+4.489%)**. Both meet the 5% instruction
margin. Branch remains **+0.67% base / +1.54% TypeScript** versus published main.
Base preparation cycles **.513383 -> .517009G (+0.71%)**; measured-window wall
**.119817 -> .119734s**. No preparation CPU-time improvement is established.
Linked Wasm remains **285,282 / 355,904 bytes**. CLI ELF text grows **24,808
bytes (+0.036%)**; data/BSS do not grow.

Repeated seven-run interleaved memory: least peak MiB / median process faults:

| Source | Local before | Branch |
| --- | ---: | ---: |
| print(0) | 33.41 / 2,105 | 33.60 / 2,098 |
| base | 62.66 / 10,609 | 63.00 / 10,465 |
| TypeScript | 86.36 / 18,792 | 86.06 / 18,785 |

First valid batch: base faults **10,624 -> 10,455**. The repeat confirms a
small fault reduction; RSS differences remain within host noise. One intervening
RSS repeat used relative cache paths and included runtime compilation; it was
stopped and preserved as `rss-repeat-invalid/`. No results from it are used.

Repeated seven-run standard head-to-head: wall seconds / least peak MiB /
median process faults (page includes preparation and execution):

| Source | Branch | Published main | QuickJS-NG in branch batch |
| --- | --- | --- | --- |
| print(0) | .017 / 33.97 / 2,090 | .012 / 33.35 / 2,077 | .003 / 3.58 / 261 |
| base | .136 / 63.21 / 10,539 | .135 / 62.29 / 10,621 | .166 / 34.93 / 8,631 |
| TypeScript | .237 / 86.33 / 18,815 | .220 / 85.95 / 18,768 | .241 / 66.17 / 16,665 |
| page | .158 / 65.20 / 11,824 | .242 / 65.28 / 11,721 | .178 / 35.06 / 8,678 |

Timing ordering changes between batches: main page was **.171s** initially;
QuickJS page in the initial branch batch was **.325s**. No durable wall-time
lead is claimed. Five-run whole-process page instruction medians: local before
**1.220511G**, branch **1.215389G (-0.420%)**, main **1.194808G**, QuickJS-NG
**1.656562G**. Page cycles **.677193 -> .645109G**. Ferro page outputs match.

## Handoff

The 5% streaming-on instruction target holds, but matching published main needs
about **6M** fewer base instructions. Profile before further representation
changes: a lexical-word count finds only 27k three-character occurrences versus
70k two-character occurrences in base (approximation, not parser instrumentation).
A 32 KiB identifier-triple bitmap is not justified by those counts alone.

Investigate valid real-script lexical/other-statement fallbacks next. Production
Unicode positions already resolve once in `direct/stream.rs`; the remaining
Unicode replay restriction belongs to diagnostic replay. Fixed startup remains
an architectural target: base's head-to-head fault gap is **1,908**, versus
**1,829** for print(0). This control comparison is not fault-site attribution.
RSS and reliable page wall-time leadership over QuickJS remain unfinished.
