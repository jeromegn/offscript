# Retained memory lane

Session 2 base: `691b2f37`; merged requested main `06c35bd3` in `555a3943`.
Manifest version remains 12; combined tiered cache identity is
`tier0-retained-oxc-native-v70`. The merge preserves deferred native views and
moves their initialization ahead of the new oxc native-lowering attempt.

## Changes

- `2c2cb4b7`: outline generated runtime body builders into cold functions.
  Signature-only views no longer visit the entry/exit pages of the complete
  builders. Baseline had 1,871 builders totaling 17.77 MB of native code, 964
  larger than a page. Outlined body builders total 16.99 MB; signatures occupy
  about 0.72 MB. Function ordering, signatures, locals and instructions agree
  with the original full/filtered views. No runtime/unit format change.
- `124ec58a`: CLI jemalloc oversize threshold 8 -> 4 MiB. Requests greater than
  4 MiB use its separate oversize arena; ordinary arenas keep one-second dirty
  and muzzy decay. This avoids mixing large temporary preparation buffers with
  smaller allocations. The library does not install an allocator. This is not
  the rejected whole-arena purge from session 1. Two and six MiB thresholds
  were also tried; four MiB gave the best RSS/fault combination on this page.
- `8dfad9ca`: the text encoder now appends a passive data payload directly to its final
  Wasm rather than copying through an intermediate section Vec. The page's
  payload is 5,374,388 bytes. This affects the text/check-encode path; the
  ordinary direct binary encoder already bypassed this helper.
- `examples/tier0_page_memory.rs` attributes independent script preparation,
  native entry loading, linking, execution, and the first native promotion.
  It samples Linux process RSS, anonymous/file RSS and peak RSS. Diagnostic
  I/O is not timed.

## Page measurements

Release CLI, CPU 10, one compiler thread, all fixed runtime engines seeded,
source/unit/native-batch caches cold. Medians of three fresh processes.
`bench/tier0/e2e.py --shared-engines --policies tiered` concatenates dom-shim,
base and the driver into **one classic script**, unlike independent linking.
Minor faults below are separate direct-child `wait4` medians, without perf's
own footprint. Counts include preparation and execution.

| Stage | e2e peak KiB | e2e instructions M | Direct minor faults |
| --- | ---: | ---: | ---: |
| Merged baseline | 170,236 | 1,265.05 | 29,359 |
| Outline body builders | 155,100 | 1,264.53 | 29,237 |
| Four MiB allocator threshold (shipping CLI) | 140,124 | 1,265.17 | 25,853 |
| Remove text-only intermediate copy | 140,508 | 1,264.83 | 25,906 |

The final binary page peak is down **17.5%**, instructions effectively flat,
and direct minor faults down **11.8%** from the merged baseline. The last row
is flat relative to its predecessor; it makes no binary-path saving claim.
Separate perf runs: baseline 1,265.94M instructions / 28,182 user faults;
outlined 1,264.00M / 27,908; four MiB 1,264.05M / 24,497; final 1,264.36M /
24,538. Perf's child-inclusive RSS is not the tiny-script floor measurement.

Allocator-only alternating runs on the same outlined binary confirmed memory
and fault reductions. Cycles were noisy: first seven-pair medians +5.0%, second
-8.5%; neither is a speed claim. Quiet integrator cycles gating remains needed.
Final seven-pair alternating merged-baseline/final medians: direct RSS
165,544/139,904 KiB, minor faults 29,394/25,829; instructions
1,264.502/1,264.431M, cycles 1,532.314/1,456.904M (-4.9%), user faults
28,057/24,319 (-13.3%). This supports keeping both wins; wall times remain noisy.
`print(0)` before/after allocator change: 39,388/40,140 KiB, 3,198/3,203 minor
faults, 60.159/60.166M instructions; essentially unchanged.

QuickJS-NG **compile and run**, using `/data/ferro-agents/probes/tier0-qjs-run`
on exactly the same concatenated page: **35,912 KiB**, **8,651 minor faults**
(median of three), correct `object,object,object,undefined` output. This replaces
session 1's less directly comparable standalone qjs CLI reference.

## Phase attribution

Representative diagnostic RSS samples (MiB), not performance measurements:

| Exact e2e script phase | Merged | Outlined | Four MiB |
| --- | ---: | ---: | ---: |
| Preparation complete | 115.4 | ~115 | 99.0 |
| Program native loaded | 126.8 | 126.4 | 110.2 |
| Runtime instantiated | 128.6 | 128.0 | 111.9 |
| First native runtime view complete | 161 | 147 | 130 |
| Execution complete | 162.9 | 153.7 | 137.5 |

At execution end, merged anon/file RSS was 107.5/55.4 MiB; outlined 113.1/40.6;
four MiB 97.0/40.4. Outlining removes file-backed compiler-page residency;
segregating large allocations reduces anonymous allocator capacity. Guest linear
memory was ~1.4 MiB resident across runtime/unit and GC heap ~4 MiB; virtual
reservations and linear capacity are not resident bytes.

Independent diagnostic, four MiB configuration, fresh process after `--warm`:
bootstrap 40,544 KiB; dom prepared/linked/executed 41,276/41,580/41,648;
base prepared 124,224, linked 129,712, first promotion begin/end 133,816/140,168,
base executed 145,892; driver/check finish 145,900. First native view alone adds
3,936 KiB, mostly file pages. These figures describe a different link path and
are not substituted for the exact e2e comparison.

Run the diagnostic with a private `FERROSCRIPT_CACHE_DIR`: first pass `--warm`
with no sources, then pass dom-shim.js, base.js, bench.js and a check script as
separate arguments. Set compiler/Rayon threads to one. Rebuilds have distinct
cache ownership identities, so warm with the same probe binary being measured.

## Validation and remaining costs

Full-versus-filtered runtime baseline comparison passes in Script, unoptimized
Script, Test262 and Browser configurations. Filtered encode-checked threshold-2 linked
corpus and independent inf corpus each pass 18 cases; the latter verifies no native work below
threshold. Arrow-function Test262 at threshold 2: **643/643**, both without and
with optional optimizations. Page stdout is correct in every accepted run.
Within each encoding mode, the large page's dumped modules are byte-identical
before/after copy removal. Text-path whole-page peak remains effectively flat.

Integrator Test262 directory: `language/expressions/arrow-function`; prior lane
coverage remains `built-ins/Function/prototype/toString` and
`language/statements/function`. Run the normal lane-check/merge gates; no gates,
runner, adapter, campaign or progress files changed.

Remaining costs: preparation's anonymous footprint still dominates and includes
live compiler data and allocator capacity;
source/catalog/bytecode materialization and independent-link descriptor copies
need ownership/layout work. Runtime Wasm remains a public Vec with ~1.5 MB copies
in process/thread views; replacing its ownership must preserve API compatibility.
Native promotion still touches generic compiler/Wasmtime code even after body
builders are separated. Session 1's explicit allocator-release API remains opt-in:
whole-arena purging previously exceeded the page-fault budget. Bounded arenas,
idle release and further transient-buffer work should be measured separately.
