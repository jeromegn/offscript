# Bounded preparation buffer reuse

Branch `agent/mem-retained`, starting merge `f28c5405` of `test262/trunk`.
Default library reuse improves source-cold System/glibc preparation faults.
**The 15% fault-reduction target is not met; the jemalloc page remains flat.**
The existing opt-in mallopt profile is unchanged and was not enabled.

Oxc allocator 0.157.0 is vendored with three focused arena changes; see
`vendor/oxc_allocator/FERROSCRIPT.md`. Large chunks use ordinary byte backing
allocations, align the arena inside them, and store the true backing pointer
and Layout in the existing footer. Alignments above 16 bytes take the original
native allocation path, avoiding excessive padding. Growth uses logical size, excluding
spare capacity. Fixed-size arenas retain their original allocator path.

`crates/preparation-buffer` lends empty buffers of at least 128 KiB. Its 8 MiB
reserve shares the existing 64 MiB per-thread warm budget and two-second idle
reaper. Prefer larger returned chunks; discard an unusable reserve on an
oversized miss. Pause returns while an AST is live, but allow borrowing; resume
before dropping/resetting that AST so setup can consume its dead chunks.
Pause handles are weak and do not prevent explicit release or idle expiry.
After the first oversized (>16 MiB used) parse, the next parse disables custom
byte caching until idle expiry. Warm and unregistered arenas use the native
allocator's original Layout. Typed arena/scoping/catalog pools still reuse
across scripts. This conservative guard replaces unrestricted across-script
byte caching: the persistent prototype raised warm TS cycles about 16%.
Final packing releases any reserve that cannot fit its complete payload.

Staged packing borrows this storage and retains its existing shrink-to-fit
before unit ownership escapes. Only temporary lazy-descriptor serialization
borrows buffers; returned metadata and ordinary descriptor encoding keep their
previous capacity behavior. No global allocator selection, environment opt-in,
process malloc policy, JS semantics, or unit/cache format changes.

The cap covers cached backing capacities, not live ASTs, unit data, Wasmtime
memory, allocator rounding, or small Arc/TLS/vector-table bookkeeping.
The base/TS packed payloads remain 4,445,732 / 5,591,928 bytes; guest data copies
and ordinary typed temporary tables remain. Shrinking a borrowed payload can
still copy under the allocator, especially jemalloc.

Measurements use CPU 18 under the shared flock, one compiler/Rayon thread,
release binaries, fixed runtime caches warm and script units cold. Probes use
System/glibc and Bowser config; CLI uses its normal jemalloc backend. Rust
builds are excluded. Host activity made wall/CPU timing noisy; no wall win is
claimed. Frozen main probes resolve to `41c09d51`, not the original `9ac4339f`.

The disabled control uses the same merged parser/lowering with `MIN=usize::MAX`:
large arena allocation and byte-buffer acquisition revert to ordinary global
allocation. It predates the pause/temporary-ownership hardening, so their costs
are charged to the candidate. Raw samples, binaries, hashes and commands are in
`target/reuse-final/` and `target/reuse-measure/disabled/`.

Eleven interleaved process samples (`tools/rss-measure.py`):

| Source | Minor faults, disabled → candidate | Least peak KiB |
| --- | ---: | ---: |
| base.js | 18,059 → 16,993 (-5.9%) | 70,788 → 74,176 |
| typescript.js | 25,225 → 24,173 (-4.2%) | 96,596 → 99,732 |

Do not claim an RSS win or that the no-worse RSS target is established. This
batch's print(0) floor is 31,244 → 34,468 KiB with zero pooled byte capacity;
most of the apparent script RSS difference follows that fixed floor. Earlier
unpaused policies added 4–11 MiB beyond the floor and were rejected. Matched
integrator RSS measurements remain important.

Seven-run `tools/vs-quickjs.py`: cells are process faults / least peak MiB.
Main-relative changes also include the merged trunk; they are not pool-only.

| Workload | Frozen main | Disabled | Candidate | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| prepare base.js | 19,177 / 70.4 | 18,081 / 69.1 | 16,996 / 72.4 | 8,604 / 35.0 |
| prepare typescript.js | 26,386 / 95.2 | 25,223 / 94.0 | 24,163 / 97.6 | 16,637 / 66.2 |
| page (prepare + run) | 17,075 / 62.1 | 16,619 / 63.1 | 16,596 / 64.4 | 8,652 / 35.1 |

Page confirmation, eleven interleaved pairs: faults 16,572
→ 16,607; least peak KiB 64,300
→ 65,936; median user+sys
191.7 → 195.4 ms. No page benefit established.

Five-pair guarded warm check, two extra preparations per process: base faults
22,982 → 22,989, peak KiB
88,760 → 89,464; TS faults
36,182 → 36,152, peak KiB
121,256 → 121,372.

`bench/tier0/prepare-measure.py` repeats measure instructions, cycles and phase
faults separately; the guarded candidate adds about 0.2% preparation instructions.
ELF file size is slightly smaller than the control; that is not a resident-code
measurement. No warm fault-count benefit is claimed.

Checks: 15 focused memory tests; exact nested link-metadata wire compatibility;
filtered `arena-list-growth` tier-0 corpus at threshold 2 and independent corpus
at infinity (both optimization settings); Test262 `language/statements/block`
40/40 normal and 40/40 optimized. Page stdout matches disabled and main.
Agent and diff checks pass. An initially unfiltered lib invocation was stopped;
no full gate was completed. The integrator runs lane-check and broader gates.

Guarded warm-only seven-pair medians (before the final high-alignment-only
fallback; ordinary AST allocations use the same ≤16-byte path): base phase faults 1,730 → 2,085 and cycles
602.0M → 607.9M; TS faults 5,276 → 5,580 and cycles 948.7M → 963.5M. The guard
removes the large persistent-pool cycle regression, not every warm cost.
The interleaved page check likewise precedes only that high-alignment fallback;
the final `vs-quickjs.py` table above uses the final build.

Next: reach the remaining fault target and validate RSS by addressing typed
preparation tables and allocator-specific output shrinking, guided by
`docs/fault-sites.md`.
Do not claim this pool alone improves jemalloc page loading or beats QuickJS RSS.
Mixed workloads with many concurrent workers still need resident-memory data;
the capacity bound is per compiler thread, not process-wide.
