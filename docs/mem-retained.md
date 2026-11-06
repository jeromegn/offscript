# Retained runtime memory

Session 3 base: `5687ad8a`, branch `agent/mem-retained`.
Runtime manifest version remains 12; no Wasm or unit-format change.

## Ownership change

The script runtime is 1,502,210 Wasm bytes. Previously, the process-wide
`Built` cache retained a Vec, and every compiler thread's `Runtime` retained
another independent Vec. Native code and auxiliary engine artifacts already
used Wasmtime's `deserialize_open_file`; auxiliary engines already instantiate
on first use. This change preserves those paths.

- The process cache now retains a verified, open raw-Wasm cache inode. It maps
  the file only while validating it or materializing bytes for a caller, then
  unmaps it. Replacement and eviction cannot invalidate the open inode.
- Private compiler-only views use the manifest and keep no Wasm buffer.
  Compilation, eval, independent scripts, background promotion and the CLI's
  deferred allocator-release callback use these views.
- The public `runtime()` and `Runtime::build` APIs retain their public mutable
  `Vec<u8>` and their existing per-thread identity. A public request after a
  metadata request materializes its own buffer. An internal request after a
  public request reuses the existing public view, avoiding a second native IR
  view. Immutable manifest/lookups/native baseline remain shared.
- The CLI's cold runtime-native compilation fallback materializes bytes only
  for `runtime_module`; it drops that buffer after compilation. A native-cache
  hit does not materialize it.
- Mapping failure falls back to positional I/O. Missing/unwritable cache storage
  uses an owned process buffer. A failed publication never adopts an old cache
  file. The original cache permission/size checks and checksum checks remain.

The steady ordinary CLI path removes one process buffer plus one buffer per
compiler thread, rather than replacing a Vec by a permanently resident mapping.
One inode is retained per initialized configuration, with the same lifetime and
configuration bound as `Built`; metadata/public views have at most two slots
per thread and configuration. Thread-local views and their mappings cannot
escape through the public API. Explicit public views and the Browser
`Compilation.runtime: Arc<[u8]>` transport boundary still own Wasm bytes.

## Measurements

Measurements and diagnostics are under `target/mem-retained/session3/` (not
committed). Baselines use the saved release CLI from the session's starting
head; each binary gets its own seeded runtime cache. Cold page caches copy
only `runtime-*` artifacts. One compiler thread, one Rayon thread, CPU 10.
All accepted page runs print `object,object,object,undefined`.

Final release CLI, compared with the starting head:

| Metric | Before | After | Change |
| --- | ---: | ---: | ---: |
| e2e peak RSS KiB (median of 3) | 141,440 | 141,932 | +0.35% |
| e2e instructions M (median of 3) | 1,264.80 | 1,259.54 | -0.42% |
| Direct child peak RSS KiB (5 alternating pairs) | 140,656 | 140,416 | -0.17% |
| Direct child minor faults (same pairs) | 25,812 | 25,028 | -3.04% |
| Perf instructions M (7 alternating pairs) | 1,264.15 | 1,259.00 | -0.41% |
| Perf user cycles M (same pairs) | 1,421.01 | 1,411.95 | -0.64% |
| Perf user faults (same pairs) | 24,510 | 24,070 | -1.80% |

The page's peak is effectively flat; this is a fault/retention improvement,
not a claimed large page-RSS reduction. User cycles are a small improvement
under shared-host conditions and still need the integrator's quiet gate.
The external minimal-script smaps snapshot (3 fresh cold-source pairs) falls
from **40,420 to 38,460 KiB RSS (-4.85%)**, with anonymous RSS falling from
**8,948 to 5,984 KiB (-33.1%)**. Only runtime artifacts are seeded for each
snapshot; a source-cache hit skips preparation and is a different workload.
Host-code RSS rises by 784 KiB in these snapshots; the anonymous saving more
than offsets it. Native-artifact RSS is 6,408 KiB in both.

Requested `rss-measure.py` comparison, Bowser probe configuration, absolute
private cache paths, medians of three captured `wait4` samples:

| Source | main RSS KiB | Final RSS KiB | main faults | Final faults |
| --- | ---: | ---: | ---: | ---: |
| print(0) | 60,320 | 39,476 | 4,401 | 2,867 |
| dom-shim | 61,008 | 39,864 | 4,449 | 2,936 |

That reference resolves to `tier0_prepare-main-06c35bd3`, so this comparison
includes prior lane commits. The starting-head CLI comparison above isolates
this session. The tool normally reports minimum peak RSS; the wrapper captures
its raw samples to report the requested medians without changing the tool.

The first file-only experiment removed ~1.5 MiB of resident anonymous memory
in a minimal-script smaps snapshot, but page peak increased from 141,440 to
143,772 KiB. That experiment alone was not accepted as a memory win. Adding
metadata-only private views produced an intermediate page peak of 138,656 KiB
and 1,259.82M instructions versus 141,440 KiB / 1,264.80M at the starting head.
Final numbers below supersede this intermediate executable.

A probe invocation with a relative `--work` disabled the private cache (the
cache requires absolute paths) and rebuilt the complete runtime. Its ~268 MiB
results are invalid for the cached fixed floor and are excluded.

## Fixed-floor attribution

The diagnostic example now reports smaps_rollup, RSS by executable code/data,
compiled artifact, other files and anonymous mappings, plus guest GC capacity,
occupied bytes, linear-memory capacities and table entries. These diagnostic
reads/allocations are not performance measurements. The CLI's minimal-script
snapshot uses `print(0); while (true) {}` to keep it alive for external smaps
sampling; it is distinct from the terminating `print(0)` peak measurement.

The final diagnostic bootstrap had 453,656 occupied GC bytes despite an 8 MiB
logical heap, 1,427 entries in each of the three code tables, 64 register roots,
one cached constant, and 23 auxiliary-engine entry slots. The normal runtime
already starts the register/constant tables empty. Engine placeholder memory
is demand-paged; logical capacities and GC reservations are not resident bytes.
The independently linked page diagnostic ends at 3,348,432 occupied GC bytes
with the same 8 MiB capacity, and 6,356,992 bytes of main linear memory. Its
process RSS is 153,076 KiB (109,792 KiB anonymous). This is a different path
from the e2e measurement, and the legacy diagnostic API also retains its public
Wasm Vec. GC growth does not explain this diagnostic's execution peak.
Changing stack reservations or the initial GC capacity without measuring
resident pages and collection work would not establish a fixed-floor saving.

## Validation and follow-up

The focused cache test covers replacement, unlink/eviction, four concurrent
readers and independent mutable results. The API-order test covers metadata
then public requests and public then metadata requests, shared metadata,
public bytes/checksum, and byte-identical compilation. Existing cross-thread
metadata isolation and descriptor/native-cache replay tests also pass.

Filtered encode-checked tier-0 corpus at threshold 2: six cases, 70 interpreter
entries and 48 native compilations, no failures. The same three files
(`tier0-arrows`, `tier0-control`, `tier0-deferred-emission`) independently linked
at inf: six cases, zero regressions and zero native compilation below the
threshold. Both compiler configurations are included. The changed mapping
test was rerun after the final mapping safety check and passes.

Integrator Test262 selections: `language/expressions/arrow-function`,
`built-ins/Function/prototype/toString`, and `built-ins/eval` (compile-only,
native promotion and eval share the changed views). No Test262 runner,
adapter, gate, campaign or progress file changed. Run the normal integrator
memory/cycles and merge gates; this session does not run checkpoint gates.

Remaining costs: explicit legacy API raw bytes, Browser transport bytes,
manifest/type metadata, native runtime code residency, and native promotion's
compiler working set. The fixed floor's host executable code is much larger
than the live guest GC data. Profile those resident code pages before proposing
another compiler/runtime representation change. This session does not change
GC growth, stacks or table sizing without evidence of a resident-memory win.
