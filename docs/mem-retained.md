# Optional-engine native cache follows active stores

## Floor split first

Final paired print(0) snapshots, KiB resident at the probe's JSON write:

| Residency | Control | Candidate |
| --- | ---: | ---: |
| Host executable text | 12,380 | 12,340 |
| Native Wasm text | 6,172 | 4,516 |
| System executable text | 1,736 | 1,796 |
| Host anonymous/COW, including file-mapping COW | 5,092 | 5,056 |
| Guest linear memory and GC | 740 | 740 |
| Other file-backed data | 8,340 | 6,292 |
| Total snapshot | 34,460 | 30,740 |

**Nine optional-engine mappings, 2,180 KiB resident / 2,612 KiB virtual,
become zero.** Their RX pages account for 1,656 KiB and their other mapped
pages for 524 KiB. This release is attributable; the remaining file-residency
difference varies and is not attributed. Anonymous residency barely changes:
freeing module metadata does not establish that malloc returned its capacity.
These snapshots count all resident mappings, not requested allocation bytes
or process peaks. The LD_PRELOAD observer copies smaps on the first stdout
write; measurements do not load it. Scratch: `target/floor-tables/`.

**The 24 MiB / 1.2k-fault floor target remains unmet.** Print peak differences
are below the host's roughly 3 MiB uncertainty. No reliable print peak or
process-fault win is claimed. Warmup still loads all four engines into one
Store; releasing them afterward cannot undo that earlier peak.

## Change and ownership

The optional-engine cache previously rooted native code, decoded metadata,
types and Engines after the last Store was gone. Reloadable modules now have
weak Module references, keyed by weak exact Engine identity. Active Stores
continue sharing the same Module; their instances own it until released.
A later realm reloads the verified native artifact after the last owner drops.

The Wasmtime fork exposes `Module::weak()` / `ModuleWeak::upgrade()`, following
its EngineWeak API. No new unsafe code, serialization format, unit identity,
Wasm imports or host/Wasm crossings are introduced. Native cache identities,
verification and ordinary compilation fallback remain unchanged.

A successful native load/publication enables weak ownership. When a disk
artifact is unavailable or publication fails, keep the prior bounded strong
cache: cacheless hosts do not recompile engines for every sequential realm.
Bookkeeping remains bounded to four Engines and four optional modules each;
expired Engine slots are removed on lookup. Weak allocation/control blocks
remain until their bounded slots are replaced, while their owned fields drop
with the last strong reference. Hits add Arc upgrades at first engine use per
Store; already-installed guest table entries need no cache lookup.

The probe is unchanged, including all four engine warmups, owned Runtime.wasm,
source ownership and phase boundaries. No embedding linker opt-ins are used.
The separate [metadata-only API](embedding-runtime-preparation.md) remains
available; its earlier adoption benefit is not included here.

## Measurements

Control is the session-start merge `fd017232`. Release-equivalent builds use
`agent-cargo.sh` and the same overrides in `target/floor-tables/build.sh`.
CPU 14 held its host measurement lock, one compiler/Rayon thread, fixed
artifacts warm, script preparation cold. Own builds/tests finished before
measurement. Compilation is excluded from runtime memory.

Two 15-pair rss-measure.py passes, reversing binary order in the second.
Values are least process-peak KiB / median process faults, control -> candidate:

| Source | First order | Reversed order |
| --- | --- | --- |
| print(0) | 34,180 / 2,202 -> 32,644 / 2,157 | 33,140 / 2,201 -> 32,056 / 2,207 |
| base.js | 74,124 / 16,558 -> 69,988 / 16,455 | 73,020 / 16,561 -> 69,664 / 16,501 |
| typescript.js | 99,720 / 23,601 -> 95,420 / 23,790 | 98,412 / 23,765 -> 95,152 / 23,649 |

Large-payload peak reductions repeat: base 3.3–4.0 MiB; TS 3.2–4.2 MiB.
Only the 2.13 MiB mapping release is directly attributed. Base faults improve
modestly; print/TS fault signs vary. CPU differences also vary: paired base
user+sys 174.83->170.50 and 179.50->179.27 ms; TS 275.37->280.61 and
275.96->271.46 ms. No broad speed win is established.

Seven-run vs-quickjs.py, least peak MiB / median faults / median wall ms:

| Workload | Candidate | Supplied main | QuickJS-NG |
| --- | --- | --- | --- |
| print(0) | 32.98 / 2,143 / 15.51 | 33.32 / 2,125 / 17.90 | 3.45 / 260 / 2.15 |
| base preparation | 68.98 / 16,473 / 175.89 | 58.23 / 10,745 / 169.39 | 34.94 / 8,632 / 172.37 |
| TS preparation | 93.17 / 23,786 / 288.33 | 83.57 / 18,906 / 263.20 | 66.20 / 16,665 / 251.84 |
| CLI page | 65.11 / 16,654 / 228.73 | 64.84 / 11,747 / 186.79 | 35.05 / 8,680 / 192.38 |

**Supplied main advanced during this session.** Its binaries were copied to
`{probe,cli}-main-final` before measurement; hashes are in baselines.sha256.
The main comparison includes other lanes' advances absent from fd017232.
The paired control above isolates this change; merge onto current trunk and
rerun the integrator gate before judging combined absolute performance.

Three Bowser prepare-measure.py windows: base instructions
878,327,037->878,374,267; TS 1,335,163,483->1,335,250,496 (both within 0.01%).
Wasm remains 285,282 / 355,899 bytes; native entry text remains 4,096 bytes.
Probe ELF grows 3,208 bytes; CLI ELF 2,480 bytes, both below 0.01%.

## Checks, risks and next step

The focused ownership test executes shared code in two Stores, drops one,
executes in the survivor, releases the last Store, and checks weak expiry.
It also verifies strong cacheless reuse and that no weak Engine root survives
other owners. A TypedFunc's independent FuncType/Engine owner is explicitly
dropped before that last assertion. The encode-checked independent corpus
`regexp-engine.js` passes at threshold 2 with both optimization options.
Test262: `built-ins/RegExp/prototype/test` and
`intl402/NumberFormat/prototype/format`, **90/90 variants at each setting**,
including FERROSCRIPT_AGENT_TEST_OPTIMIZED=1. agents.py check and diff --check
pass. No checkpoint gates or full corpora were run.

Risk: sequential realms without overlapping owners pay native reload/decoding;
active/concurrent Stores retain shared code. Disk eviction can require a later
compile. Cacheless retention keeps its previous four-Engine bound. The final
measurements do not prove a page speedup or a print fault reduction.

Rejected experiments are retained only in target/: instruction/fault-profiled
embedding layouts changed print faults by tens and no reliable peak amount;
a compact WAT opcode dispatcher reduced code size but process instructions
only 0.05%, with no reliable memory win. Neither change ships.

Next: integrate with the newer preparation wins, then attribute the remaining
~12 MiB host text and ~4.4 MiB runtime text. The library's multi-script bootstrap
still prints/encodes WAT; source-independent binary bootstrap metadata could
avoid touching compiler/parser code, but needs its own measured, guarded design.
