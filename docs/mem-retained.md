# Private preparation memory: reclaim at idle, preserve warm pages

This session fixes the failed `4272d162` gate after merging `test262/trunk`
(`d35f1ca4`). Matched synchronous/idle-policy binaries and raw results are in
`target/private-idle/`. Supplied main probe/CLI resolve to `72d20271`.
No probe phases, optional-engine warming, sources or engine settings changed.

## Attribution and policy

The pending branch removes the Bowser example's owned runtime Wasm image through
`RuntimePreparation`, retaining the mutable `Runtime.wasm` API for compatibility.
The example's native loader no longer clones that image. Bowser must adopt the
metadata API to get that saving. Other callers already using metadata need no
change. No runtime format/cache identity changed.

The rejected commit also called `malloc_trim(0)` after every independent snapshot
compilation, before native compilation/linking. That can discard pages needed by
the following phase. Its gate reported base cycles +7.7% and faults +6.2%.
This session removes those calls from both snapshot entry points. There is no
new allocation, conversion, copy, cache or retained root on either return path.
System allocator reclamation remains at the existing two-second pool expiry and
explicit `target::release_preparation_memory` boundaries. Idle batches trim once,
outside registry/scratch locks; bounded live pool storage remains reusable.
The CLI's jemalloc decay/release policy is unchanged.

Matched measurements reproduce the extra faults from synchronous trimming, but
not the earlier cycle regression. Removing synchronous trimming restores main's
fault level; repeat measurements below assess cycles directly. More memory stays
resident during active preparation. This tradeoff is intentional: it preserves
idle private-memory savings without discarding warm pages between phases.

## Private-dirty and malloc attribution

Linux/glibc, warmed and fsynced cache files, CPU 14 under the measurement lock.
A preloaded diagnostic samples `/proc/self/smaps` and `mallinfo2` at JSON output,
after a three-second hold, and at shutdown. Diagnostic trims follow those samples;
they are excluded from the performance measurements. Output/idle samples retain
the realm and prepared artifact; shutdown follows their destruction.

| Private dirty, KiB | Main | Synchronous trim | Idle-only trim |
| --- | ---: | ---: | ---: |
| print(0), output | 5,372 | 3,848 | 3,832 |
| print(0), three seconds idle | 5,372 | 3,848 | 3,832 |
| print(0), shutdown | 3,140 | 3,144 | 3,128 |
| print(0), diagnostic trim after shutdown | 2,172 | 2,180 | 2,164 |
| base.js, output | 34,412 | 29,276 | 32,888 |
| base.js, three seconds idle | 33,900 | 27,252 | 27,312 |

The print(0) output split, in KiB:

| Allocator accounting | Main | Idle-only |
| --- | ---: | ---: |
| Live malloc arena chunks | 2,243 | 2,242 |
| Owned runtime image mapping | 1,528 | 0 |
| Other malloc mappings | 148 | 148 |
| Free arena capacity | 265 | 262 |
| Resident pages reclaimable by diagnostic trim | 0 | 0 |

Logical malloc sizes are not resident-memory measurements and cannot be summed
with private dirty without qualifications. The remaining roughly 1.4 MiB beyond
live malloc accounting includes guest memory, stacks, allocator metadata, COW
pages and fragmentation. Prior mapping attribution placed guest GC around
460 KiB and file-mapping COW around 748 KiB; those categories were not reprofiled
here. At shutdown the idle candidate has 877 KiB live chunks and 1,503 KiB free
capacity; a trim reclaims **964 KiB resident**, leaving 2,164 KiB private dirty.
Thus freed capacity is material after realm destruction, but not at small-script
live output. Process shutdown does not guarantee another idle/release boundary.

For base.js at output, idle-only has 7,425 KiB arena live, 9,423 KiB free capacity
and 10,208 KiB malloc mappings. After idle: 6,663 KiB live, 10,061 KiB free and
9,692 KiB mappings. Private dirty drops 5,576 KiB; another diagnostic trim saves
nothing. Main still has 5,008 KiB reclaimable after its existing pool-only expiry.
The remaining free capacity is fragmented or nonresident, not a promised RSS win.

## Preparation measurements

Release builds via `scripts/agent-cargo.sh rustc --release`; compilation excluded.
CPU 14, host-wide lock, one compiler/Rayon thread. Nine interleaved process runs
use `tools/rss-measure.py`; RSS is least-of-nine, CPU is median user + system.

| Bowser workload | Main RSS KiB | Idle-only RSS KiB | Main CPU ms | Idle-only CPU ms |
| --- | ---: | ---: | ---: | ---: |
| print(0) | 34,548 | 32,108 | 11.02 | 10.74 |
| base.js | 63,988 | 61,928 | 120.39 | 120.97 |
| typescript.js | 88,208 | 85,964 | 197.44 | 195.44 |

A matched synchronous/idle comparison gives base peak 57,880 -> 61,672 KiB,
TS 78,160 -> 85,336 KiB. Removing synchronous trimming gives up that active peak
saving; idle private dirty is essentially preserved. Small-script RSS movement
is below the host's ~3 MiB noise threshold, so the image saving is established by
private/malloc accounting instead.

Seven interleaved `bench/tier0/prepare-measure.py` samples, total window:

| Bowser counter | Main least / median | Idle-only least / median |
| --- | ---: | ---: |
| base cycles | 495,638,615 / 517,533,528 | 489,583,621 / 496,663,941 |
| base faults | 7,188 / 7,196 | 7,194 / 7,197 |
| TS cycles | 762,438,032 / 767,048,027 | 772,793,615 / 789,344,627 |
| TS faults | 12,319 / 12,322 | 12,278 / 12,342 |

Matched synchronous -> idle base faults: least 7,583 -> 7,181, median
7,649 -> 7,195. Cycle medians in that comparison are 476.8M -> 481.5M;
the previous +7.7% cycle regression does not reproduce in this batch.
A nine-sample repeat gives base Bowser cycles 487.16M / 501.45M ->
486.61M / 500.65M (least / median), faults 7,190 / 7,192 -> 7,194 / 7,198.
TS cycles are 839.52M / 851.73M -> 844.36M / 861.69M (+0.6% / +1.2%);
faults 12,281 / 12,320 -> 12,322 / 12,355. Instructions differ by less than
0.02% against main on both large sources across the two batches.
Probe ELF grows 18,464 bytes (0.03%); CLI grows 12,552 bytes (0.02%).

Seven-run `tools/vs-quickjs.py`: candidate / QuickJS-NG peak MiB and wall seconds:
print 30.2 / 3.6, .018 / .002; base 59.1 / 34.9, .131 / .195;
TS 82.8 / 66.2, .221 / .245; CLI page 64.7 / 35.1, .459 / .469.
Host timing varies substantially between batches; no general speed win claimed.
The 25 MiB startup peak and 2 MiB private-dirty targets remain unmet.

## Validation and next step

All 20 pool/reuse/expiry tests, four snapshot tests and the metadata-handle
ownership/execution test pass. Test262 passes 90/90 variants at ordinary and
optimized settings. `scripts/agents.py check --path .` and `git diff --check` pass.
Raw logs live in `target/private-idle/`.
For integrator Test262 selection: `built-ins/RegExp/prototype/test`.
No checkpoint gates, full corpora or full Test262 runs performed here.

Next: attribute live startup/engine-compile scratch and allocations surviving
realm destruction. Remaining costs include live runtime/native metadata and
fragmented pages. Avoid reinstating unconditional synchronous glibc trims;
explicit memory pressure can trade warm-page reuse for immediate reclamation.
