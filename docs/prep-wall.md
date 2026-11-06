# Preparation memory after parsing

Branch `agent/prep-wall`; started at `439f171b`, merged main `d31f049d`.
This session profiles post-parse ownership and reduces retained body/setup storage.
**The 5% base.js peak-RSS target was not reached.** No checkpoint gates were run.

## Changes

- Trim completed body vectors before retaining the next function; reserve the
  exact scope/layout tail when placing bytecode.
- Store symbolic name/string/layout indices in their bytecode operand slots.
  Fixup tables contain four-byte offsets instead of 16-byte offset/index pairs;
  jump/context offsets are four bytes. Returned bytecode is address-space checked.
- Use dense catalog IDs for the prepared-body table. Retire visited admission
  records; release admission, helper-position/context and stub buffers at last use.
- Body names use eight-byte entries for ASCII spellings of at most seven bytes,
  with an owned CompactString table for other spellings. Ordering and indices
  stay unchanged. All strings remain independent of the parse arena.
- Transfer canonical-name keys out of their map and free its buckets before
  encoding link records. Release consumed site/raw-segment bookkeeping early.
  Compact the free-capture vector before sharing the Program.
- Unit format, bytecode ABI and cache identity are unchanged.

The name representation has a tradeoff: against the already trimmed/u32 variant,
base.js name capacity falls 1,038,774 -> 538,910 bytes, but TypeScript rises
1,693,534 -> 1,841,598 bytes. Body records grow 496 -> 520 bytes. Including that
fixed cost, the changes save 427,792 bytes on base.js and add 213,800 on TypeScript.
A future dense fallback for long-name-heavy bodies could remove the latter cost.

## Allocation accounting and lifetimes

Build the diagnostic probe with:
`scripts/agent-cargo.sh rustc --release --example tier0_prepare --features probe-allocation-accounting`.
Set `PROBE_ALLOCATIONS=1`. Ordinary performance probes omit that feature.
Accounting records global Rust requested live bytes, allocation/reallocation
traffic and peaks between phase boundaries. Reallocation traffic is not a copy
count. It excludes allocator slack, internal realloc overlap and Wasmtime mappings.
Start/end live bytes are relative to enabling before runtime startup.
Body diagnostics additionally count lengths/capacities and actual inline layouts.

Receipts are under `target/prep-wall/s14/`: `allocation-{base,typescript,page}.*`,
`base-profile.*`, `typescript-profile.*`, `page-profile.*`. Baseline accounting is
post-merge, before this session's storage changes. The page probe covers both a
combined source and independently linked dom-shim/base/bench scripts.

| Storage | base.js length / capacity, MB | TypeScript length / capacity, MB | Lifetime / alive at emission peak |
| --- | --- | --- | --- |
| Full body records | 1.562 / 1.562 | 1.424 / 1.424 | Emission through placement; yes |
| Body code | 2.855 / 2.972 | 2.537 / 2.752 | Emission through per-body placement; yes |
| Operand tables | 0.473 / 0.526 | 0.622 / 0.663 | Emission through operand patching; yes |
| Names, including fallback heaps | 0.473 / 0.539 | 1.751 / 1.842 | Emission through name placement; yes |
| Literal vectors and data | 0.911 / 1.095 | 0.948 / 1.094 | Emission through literal placement; yes |
| Scope/layout tables | 0.141 / 0.195 | 0.365 / 0.509 | Emission through placement; yes |
| Creator/context/site tables | 0.677 / 0.686 | 0.889 / 0.899 | Emission through recipes/placement; yes |
| Packed unit data | 4.757 / 5.021 | 6.446 / 8.389 | Setup onward; no; final capacity shrinks to length |
| Relocation table | 190501 / 266720 records | 283544 / 524288 records | Setup through encoding; no; 16 bytes/record |
| Name-use table | 68948 / 131072 records | 82429 / 131072 records | Setup through encoding; no; 8 bytes/record |

Prepared-body slots: base 15,451/15,452; TypeScript 21,453/21,454 (length/capacity).
Name-map entries: 19,524/28,672 and 32,018/57,344; owned name bytes 538,842 and
1,835,208. Buckets now die during packing rather than overlapping link encoding.
The free-capture shrink releases 114,096 bytes on base and 675,504 on TypeScript.
Functions/batches were already compacted by OwnedTables; inner batch vectors
still require many small allocations (15,438 batches on base, 21,453 on TS).

Measured Rust allocation traffic / net retained, MiB, for selected phases:

| Phase | base before -> after | TS before -> after |
| --- | --- | --- |
| Reachable emission | 25.4/12.5 -> 22.1/7.4 | 30.2/14.7 -> 29.7/9.0 |
| Placement | 20.2/-1.8 -> 19.2/2.1 | 19.7/-2.9 -> 19.5/1.4 |
| Pack final data | 5.1/+0.3 -> 5.1/-0.7 | 7.1/-0.9 -> 7.1/-2.9 |
| Encode link records | 2.3/+1.5 -> 2.3/+1.5 | 3.4/+2.3 -> 3.4/+2.3 |
| Link | 2.8/+0.4 -> 2.8/+0.4 | 5.0/+1.5 -> 5.0/+1.5 |

Placement's higher net is expected: it consumes smaller symbolic buffers now.
The largest live Rust window remains emission, while parse/semantic/catalog data
is still live. Packed buffers, encoding and link are later, substantially smaller
windows. Link also writes roughly 5/6 MB into guest linear memory, outside these
Rust allocation counts. Independently linked page RSS peaks during execution,
not preparation (about 136 MB in the diagnostic run).

## Measurements

Reference snapshots are byte copies of `/data/ferro-agents/probes/tier0_prepare-main`
and `ferroscript-main`; SHA256s: `references.sha256` in the receipt directory.
One CPU (14), one compiler thread, cached fixed runtimes, fresh script preparation.
Five interleaved samples; median wait4 RSS/faults. The upstream rss-measure reports
minimum RSS: a scratch copy also retains raw samples and computes the median.
Always pass an **absolute --work**: relative cache paths silently disable caching;
those early inflated samples were discarded.

| Workload | Peak RSS KiB main -> branch | Minor faults main -> branch |
| --- | --- | --- |
| print(0) | 33924 -> 34488 | 2693 -> 2685 |
| base.js | 111956 -> 107912 (-3.6%) | 28465 -> 27462 (-3.5%) |
| TypeScript | 150488 -> 145952 (-3.0%) | 43775 -> 42378 (-3.2%) |
| Page, CLI tiered | 143500 -> 141832 (-1.2%) | 28015 -> 27765 (-0.9%) |

Preparation instructions: base 891.7M -> 896.2M (+0.5%); TS 1392.9M -> 1397.2M
(+0.3%). Bowser cycles: base 775.8M -> 773.2M; TS 1952.1M -> 1949.0M.
CLI cycles were noisy: base's first median +7.0%, repeat 1222.6M -> 1199.3M
(-1.9%); TS's latest -10.3%, earlier +15%. Quiet integrator repetition is needed.
Preparation faults fall 4.1–4.2% on base and 3.7–3.8% on TS.
Page instructions 1231.6M -> 1215.6M (-1.3%); cycles 1650.8M -> 1125.1M
(too noisy for a causal speed claim). Page uses e2e.py; a scratch copy adds
cycles/faults to its existing collector. All page checks return the expected output.
Host probe ELF text grows 58,500,243 -> 59,085,539 bytes (+1.0%). Base guest
length is unchanged; TS metadata is 207 bytes larger (+0.009%, also present in
the post-merge baseline). Native entry text is unchanged. Fixed costs count in RSS.

Native page snapshots include smaps. Jemalloc stats mallctl returned no counters.
Explicit pool release in the probe did not establish a residency win: single-run
peaks 136324 vs 137392 KiB. Production warm-pool policy was not changed.
Zero-run body compression was tested and removed: RSS gains were inconsistent,
instructions rose 4.8% even after optimization, and fault improvements shrank.

## Checks and next step

Six direct tests, six deferred tests, the ordinary wide-operand JS case, and
three filtered corpus fixtures at threshold 2 with encode checking and independent
inf all pass (both compiler options). Filters: `tier0-preparation-operand-tables`,
`tier0-preparation-name-storage`, `tier0-eval-expressions`. Agent check passes.
Integrator Test262 directories: `language/expressions/function`,
`language/statements/try`, `language/literals/string`, `language/statements/block`.

Remaining: body code still copies into packed data; canonical name bytes have
independent artifact storage; catalog metadata survives setup; relocation and
packed growth allocate temporary capacity. Removing those later copies alone
will not address the measured peak. Prioritize lazy per-function emission or
shorter AST/semantic overlap, coordinating the latter with agent/mem-prep.
Flattening batch metadata could also remove thousands of tiny allocations.
