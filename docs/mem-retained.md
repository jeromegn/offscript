# Startup: read owned runtime bytes without a mapping copy

Branch `agent/mem-retained`. Opened with merge `4a3c6dce` from
`test262/trunk`; precomputed engine hashes remain intact, and the parked
idle engine-root release stays reverted.

## Changes

`670ed752` repairs stale integration-test initializers. Requests in debugger,
delete-identifier and object-extensibility tests now provide `module: false`
and an empty path. Four unoptimized-options fixtures inherit new engine fields
from `Default`. `scripts/agent-cargo.sh check --tests` passes.

The startup change addresses `RuntimeImage::read(keep = true)`. The public
runtime API requires an independent mutable Wasm Vec, but previously verified
a read-only mapping and then copied it into that Vec. The 1,502,770-byte
runtime therefore temporarily occupied both file-backed and owned resident
pages. Earlier attribution counted 366 destination-copy faults and 27 faults
in the mapped checksum scan; see [fault-sites.md](fault-sites.md).

Owned reads now use positional I/O directly into spare Vec capacity, then
verify the existing checksum. Interrupted reads retry, partial reads advance
only over initialized bytes, and EOF/errors drop the partial buffer. There is
no preclear or second user-space copy. Metadata-only reads retain the mapped
checksum path and allocate no runtime Wasm Vec. Native cache misses and
non-Unix behavior are unchanged. No serialized format or cache identity changes.

Cost: one allocation of the recorded file length, one ordinary pread when the
file is read in full, and one checksum scan of owned bytes. Multiple preads
occur only for partial reads or interruption. Kernel copying into the required
owned buffer remains. No new cache, retained root, queue, host/Wasm crossing,
or allocator policy is introduced. Existing descriptors remain independent
of replacement/eviction and concurrent file cursors.

## Measurements

Release builds through `scripts/agent-cargo.sh rustc --release`. Warm fixed
runtime/engine caches, source-cold preparation, one compiler/Rayon thread.
Measurement receipts and scripts are in `target/runtime-read/`. Initial
relative-cache-path runs were discarded; all reported runs use absolute work
paths. Main reference resolves to the supplied `9ac4339f` binaries. An isolated
baseline was rebuilt after the opening merge and initializer fixes, before the
runtime read change. Both comparisons use identical probe source/configuration.

Nine interleaved pairs on CPU 18 under the host measurement flock. Peak RSS
is the least sample; faults are process `wait4` minor-fault medians:

| Preparation | Main / lane peak KiB | Main / lane faults |
| --- | ---: | ---: |
| print(0) | 32,164 / 31,852 | 2,196 / 2,143 |
| base | 78,512 / 77,716 | 19,180 / 19,120 |
| TypeScript | 103,040 / 102,704 | 26,470 / 26,406 |

The isolated comparison measures today's change rather than earlier hashes
and the opening trunk merge:

| Preparation | Before / after peak KiB | Before / after faults |
| --- | ---: | ---: |
| print(0) | 32,324 / 32,468 | 2,167 / 2,137 |
| base | 78,388 / 78,284 | 19,134 / 19,108 |

Process-fault savings are modest (30 for print, 26 for base); isolated RSS is
mixed, so there is no established peak-memory win. Whole-process instructions
on CPU 19, nine print pairs and three base pairs, main / before / after:
print 78.598 / 76.027 / 75.961 million; base 931.999 / 928.623 / 928.607 million.
Today's isolated print reduction is only 0.087%; do not attribute the larger
main difference to this patch. Cycles and timings were noisy; no speedup is
claimed. User-only perf faults fall about 400, but most destination faults
moved into kernel I/O. Only the process counts above establish fewer faults.

`prepare-measure.py`, three pairs, includes instructions, cycles and faults.
Bowser base total-window instructions main -> lane: 845.659 -> 844.874 million;
print: 139,131 -> 136,705. Runtime loading is outside that window, so those
changes reflect the other commits, not this read optimization.

ELF audit before -> after: file 64,482,544 -> 64,484,008 bytes; text
37,407,216 -> 37,405,808; rodata unchanged at 9,781,248. The host image does
not gain a large code/data section. A second nine-pair isolated run on CPU 19 found print faults 2,197 -> 2,125
and base 19,144 -> 19,134. Least peak KiB: print 31,900 -> 34,488, base
78,028 -> 74,984. This confirms the modest fault direction while showing why
an RSS claim is unsupported.

`vs-quickjs.py`, CPU 19, seven runs; wall medians, least RSS:

| Workload | F / Q wall s | F / Q RSS MiB | F / Q process faults |
| --- | ---: | ---: | ---: |
| print preparation | .014 / .002 | 31.5 / 15.6 | 2,149 / 232 |
| dom-shim preparation | .015 / .002 | 32.3 / 15.6 | 2,220 / 268 |
| base preparation | .176 / .157 | 76.5 / 34.9 | 19,117 / 8,605 |
| TypeScript preparation | .248 / .228 | 100.4 / 66.3 | 26,353 / 16,638 |
| page | .278 / .247 | 64.9 / 35.1 | 17,092 / 8,653 |

The small fault reduction does not close the QuickJS gap. One prior harness
CLI seed failed with stderr suppressed; its standalone retry and the complete
fresh harness rerun succeeded. The original cause is unresolved; both logs
remain in the scratch receipts. No page improvement is attributed to this
change: ordinary metadata-only CLI startup retains its existing read path.

The expected physical saving is the transient runtime-file mapping, not the
required mutable Vec. Whole-process peak RSS can occur later, after this
mapping would already have been dropped. Do not describe avoided copying or
lower fault counts as a demonstrated peak-RSS win without paired evidence.

## Correctness and handoff

- `check --tests` passes after the separate initializer repair.
- Concurrent owned reads preserve mutation independence after replacement and
  unlink/eviction (`stored_bytes_survive_replacement_and_eviction`).
- New focused owned-read unit coverage checks 1-byte, 4,097-byte and 1 MiB
  patterned buffers, independent mutation, and truncation after recording length.
- Public-first and metadata-first runtime requests preserve public Wasm bytes,
  shared metadata/lookups, and byte-identical compiled units.
- Filtered `tier0-runtime-metadata` corpus passes at threshold 2 with
  `FERROSCRIPT_CHECK_ENCODE=1`.
- `git diff --check` and `scripts/agents.py check --path .` pass.

- `check --lib --no-default-features` passes for the embedding configuration.
- Test262 `language/statements/debugger`: 4/4 variants pass in both the default
  and `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1` settings.

Integrator selection: `language/statements/debugger` and
`language/expressions/delete` exercise the initializer repair. Every cached
runtime load exercises the I/O path; there is no new JavaScript behavior.

Risk is confined to owned cached-file reads. The unsafe Vec length update is
bounded by spare capacity and the initialized prefix returned by rustix. A
truncated file is rejected rather than exposing partially initialized bytes.
Checksum validation still follows every successful read. Cold runtime builds
continue owning their original Vec; public API mutability remains unchanged.

Remaining startup costs: the public mutable runtime Vec, module/type decoding,
function-reference initialization, guest bootstrap and GC, and the host text
floor. The prior floor attribution assigns module decoding 61 faulting malloc
pages plus string/table growth, type registration 50 pages, and funcref
initialization 55 pages. Compact immutable module metadata deserves a separate
measured experiment; this change makes no claim to remove those costs.
