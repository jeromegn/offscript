# Host startup text and relocation data

Branch `agent/mem-retained`, merged `a71575b5` at `6383d57d` (unit cache
identity v86). This session changes only Linux x86-64 optimized CLI placement
hints and diagnostic tools. Evidence is under `target/mem-retained/session11/`
(uncommitted). Previous allocator, borrowed-manifest and lazy-compiler changes
remain in effect.

## Cost and change

A cached runtime still touches scattered executable pages during host setup,
metadata decoding, source preparation and teardown. Linux fault-around maps
neighboring functions that were never executed. This is fixed process startup
cost, rather than per-guest-operation allocation traffic.

The startup layout adds 112 function-section hints from cached-runtime,
source-cold print/dom-shim fault and instruction samples. Moving those functions
together avoids bringing in cold neighbors. No code is removed, no calls are
redirected, and no runtime allocation, copying, cache or retention is added.
Unmatched sections keep ordinary placement. Existing platform/profile guards
and `FERROSCRIPT_HOST_STARTUP_LAYOUT=0` still apply. Runtime and unit formats
are unchanged; no additional cache identity bump is needed.

`bench/tier0/host-resident-profile.py` reads present PTE bits from a stopped
process's pagemap, or saved file-page offsets, and intersects them with ELF
sections and symbol extents. JSON includes attribution by defining crate and
function, with padding separate and overlapping aliases counted once.
Generic instantiations belong to their defining crate (for example core drop
code), not necessarily to the type appearing in their arguments. These are
resident bytes, **not executed instructions**; mincore alone cannot establish
process RSS. Example:

```
python3 bench/tier0/host-resident-profile.py --binary PATH --pid PID --output OUT.json
```

`host-text-profile.py` now documents instruction sampling and preserves the
loader-metadata boundary symbols when regenerating the linker script. It
previously dropped these required symbols. Missing hints remain harmless.

## Focused measurements

Release CLIs, one compiler/Rayon thread, cached runtime/engine artifacts,
source-cold private cache per process. Artifacts are rekeyed between the
layout-only binaries; runtime formats and content are identical. Every run
checks exact output. These are focused comparisons, not checkpoint gates.
The page is dom-shim + base from the earlier e2e fixture.

Nine alternating pairs on CPU 9, direct-child wait4 medians:

| Workload | Peak RSS KiB before -> after | Minor faults before -> after |
| --- | ---: | ---: |
| print(0) | 19,292 -> **18,440** | 1,571 -> **1,568** |
| dom-shim.js | 20,816 -> **19,648** | 1,659 -> **1,650** |
| dom + base page | 116,308 -> **115,484** | 24,781 -> **24,768** |

Page perf medians: instructions 1,249,849,321 -> 1,249,815,923 (-0.003%);
cycles 898,063,237 -> 899,618,519 (+0.17%); user page faults
24,096 -> 24,109 (+0.054%). CLI size is unchanged: **88,833,192 bytes**.

An earlier seven-pair CPU 10 run gives print/dom/page peak RSS
19,344/20,804/116,164 -> 18,624/19,500/113,076 KiB, with faults
1,571/1,661/24,776 -> 1,571/1,645/24,761. Instructions rose 0.015%; cycles
rose 5.7%. The quieter repeat above did not reproduce the cycle increase.
A byte-identical safe-ICF control also had a 19% cycle difference on CPU 10;
shared-host timing and allocator decay make small RSS/cycle changes noisy.
The repeated small-script RSS reduction and text attribution support the win;
no precise page-RSS saving beyond the reported medians is claimed.

## Attribution and remaining data

End-of-print pagemap snapshots (diagnostic preload only): resident host text
7,402 -> 6,806 KiB. A separately stopped, freshly prepared
`print(0); while(true) {}` process gives 7,598 -> 6,842 KiB. Source-cache hits
omit preparation code, so these must not be compared with source-cold runs.
The preload snapshots attribute resident text as follows (KiB):

| Defining crate/group | Before | After |
| --- | ---: | ---: |
| ferroscript | 1,205 | 1,076 |
| core | 1,169 | 990 |
| alloc | 642 | 542 |
| wasmtime | 569 | 564 |
| std | 449 | 424 |
| hashbrown | 377 | 368 |
| wasmtime_internal_cranelift | 198 | 146 |
| Boa crates combined | 269 | 226 |

Large resident neighbors include wasmparser's Operator formatter and compiler
translation code. Their residency does not show they run on a cache hit.
No Boa usage was edited. Anonymous/C/padding and generic core code prevent
these crate totals from being a complete subsystem ownership attribution.

There are **71,827 relative relocations**. `.data.rel.ro` contains 42,611
pointers into rodata, 14,644 into text, and 4,218 into RELRO itself.
The loader writes 291 RELRO pages and 21 GOT pages. Resident section bytes
remain about 1,164 KiB RELRO and 78 KiB GOT after placement. Packing input
records cannot eliminate these relocated target pages.

Tested `-Wl,--icf=safe`: byte-identical CLI, no benefit. Tested
`-Wl,-z,pack-relative-relocs`: `.rela.dyn` shrinks to 3,432 bytes plus a
20,472-byte RELR section; CLI shrinks 1,703,192 bytes to 87,130,000.
Five CPU 9 pairs give print/dom/page faults 1,567/1,649/24,769 ->
1,541/1,623/24,748. Peak RSS 18,544/19,624/115,404 ->
18,344/19,844/115,164 KiB; no consistent RSS gain. RELRO/GOT sizes remain
unchanged. This adds `GLIBC_ABI_DT_RELR` (glibc 2.36), so it is **not enabled**:
the current mandatory baseline stays glibc 2.34. Existing consumed-RELA
page discard already removes most steady input residency.

Further data reduction needs fewer absolute pointers, not just relocation
packing. One anonymous 70,512-byte char-to-slice table matches regex-syntax's
simple case-fold table; TypeScript diagnostic tables are another candidate.
Compact offsets or narrower dependency features merit separate validation;
blanket Unicode disabling, unsafe ICF and changing PIE are not proposed.

## Validation and integration

Release CLI exact-output checks pass at threshold 2 for
`tier0-deferred-name-integrity`, `tier0-linked-units`, `intl-number-format`
and `temporal-zoned`; CLI help passes. All measured print/dom/page runs pass.
Diagnostic scripts compile, and attributed function-byte totals equal the
executable section-byte totals in both saved captures. Diff whitespace and
`scripts/agents.py check --path .` pass.

No local Test262 or checkpoint gates were run. Integrator Test262 selections:
`language/expressions/call`, `language/expressions/new`, `intl402/NumberFormat`.
Next: run the integrator's quiet gates and refresh hints after Boa removal.
Residual text is still mostly fault-around neighbors; RELRO remains dirty
because its absolute pointer targets must retain relocated values.
