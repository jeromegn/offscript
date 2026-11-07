# Startup: precompute embedded engine identities

Branch `agent/mem-retained`, based on `8719edc2`; opening merge of
`test262/trunk` was already up to date. One deliverable: native engine cache
hits no longer scan the embedded Wasm images. The parked nursery change stays
reverted. The preceding store-owned module lifetime change remains intact.

## Cost and change

`engines::compile` previously passed each immutable embedded image through
`sha256` before trying its native cache entry. The preparation probe's fixed
seed uses RegExp, Intl and Temporal even for print(0), scanning 991,508 bytes
per process. Sequential stores that reload an expired weak module repeat this
work. The ASCII normalization seed does not load the normalizer.

`build.rs` now computes all four SHA-256 strings from the exact input files,
with Cargo change tracking for each image. Each private engine Spec carries
its generated identity. Cache lookup uses that string; only a cache miss
passes the embedded image to Wasmtime. Filenames still bind the executable,
exact Wasm SHA-256 and Wasmtime configuration. No artifact format, public API,
unit identity, runtime behavior or guest code changed.

Runtime fixed cost: four 16-byte string fields and 256 digest characters,
plus alignment. Three warm seed loads avoid three temporary 64-byte digest
Strings as well as the scans; cache-name allocation remains. The build script
reads one image at a time (largest 350,163 bytes). There is no runtime cache,
new root, queue, copied image, host/Wasm crossing or environment branch.

## Attribution

Fresh release snapshots at the first stdout write, Bowser configuration,
fixed caches warm. An LD_PRELOAD diagnostic saves smaps and present executable
file pages from pagemap. These snapshots are live residency, not peak RSS.
The same hook was used for both binaries. Fault addresses were recorded with
`perf record -e page-faults:u -c 1 -d --call-graph fp --user-callchains`.
Release callchains are partial; addresses independently identify the exact
embedded blobs and the SHA-256 digest leaf. See the earlier frame-pointer
allocation attribution in [fault-sites.md](fault-sites.md).

| Host image region | Before / after resident KiB |
| --- | ---: |
| Text | 11,719.9 / 11,699.7 |
| Read-only data | 3,146.1 / 2,262.5 |
| Dynamic relocation records | 839.3 / 839.5 |
| Relocated read-only data | 517.7 / 517.8 |

Embedded regex/Temporal/Intl images have 16 directly attributed faults before,
zero after. Their resident bytes fall from 991,508 to 134,015; neighboring
accesses still bring in parts of those images. Whole host read-only residency
falls 904,832 bytes (883.6 KiB). This establishes avoided host data touches.

The remaining text floor spans Ferroscript (2.48 MB), core (1.79 MB), alloc
(1.00 MB), Wast (0.67 MB), Wasmtime (0.62 MB), hashbrown (0.50 MB), parsers
and other crates. Present bytes include cold neighbors from fault-around.
Before-change fault leaves include memmove 452, sysmalloc 251, malloc 101,
loader relocation 167, first minor GC 82 and funcref initialization 58.
These are sample counts, not unique pages, allocation sizes or RSS.

The public runtime image copy, module/type decoding, function references,
manifest index and runtime instantiation remain. The ELF placement experiment
is retained only in scratch; no placement annotations ship in this change.
A DWARF attempt lost samples and found no usable hash stacks; it is excluded.

## Measurements

Release executables built through `scripts/agent-cargo.sh rustc --release`.
One compiler/Rayon thread, quick units, CPU 18 or 19 under the host measurement
flock. Source-cold inputs and warm fixed runtimes. Timings were noisy; no wall
or CPU speedup is claimed. Scratch receipts and helpers: `target/host-floor/`.

Nine interleaved preparation pairs from `tools/rss-measure.py`: least peak RSS
and median process minor faults. Reference is the supplied main probe
(`9ac4339f`); page is nine interleaved release CLI pairs, copied runtime-only
caches and identical checked output.

| Workload | Main / lane peak KiB | Main / lane faults |
| --- | ---: | ---: |
| print(0) preparation | 34,300 / 34,968 | 2,170 / 2,115 |
| dom-shim preparation | 34,944 / 34,840 | 2,244 / 2,168 |
| base preparation | 80,564 / 78,620 | 19,142 / 19,013 |
| page | 65,200 / 66,308 | 17,093 / 17,098 |

Peak RSS is mixed against main. Independent seeds varied by several MiB;
the page and print rows above must not be described as peak-memory wins.
An isolated nine-pair comparison against this session's pre-change binary
removes the preceding module-lifetime change:

| Preparation | Before / after peak KiB | Before / after faults |
| --- | ---: | ---: |
| print(0) | 32,516 / 31,260 | 2,182 / 2,176 |
| dom-shim | 32,252 / 31,536 | 2,224 / 2,228 |
| base | 76,372 / 74,996 | 19,058 / 19,066 |

Whole-process perf stat, interleaved on CPU 18, seven pairs for small inputs
and three for base (startup is included):

| Preparation | Main / pre-change / lane instructions, millions |
| --- | ---: |
| print(0) | 78.589 / 79.068 / 76.515 |
| dom-shim | 81.550 / 82.036 / 79.491 |
| base | 932.096 / 935.195 / 932.598 |

Print instructions improve 3.23% against the pre-change binary, 2.64% against
main. The host-data and instruction reductions are the established wins.
The standard vs-QuickJS run still trails QuickJS's small-script floor; its
complete table is in `vsq-hashes.log` and `vsq-hashes/vs-quickjs.json`.
Preparation-window measurements are recorded separately; they exclude the
fixed seed and therefore are not the measurement of this startup saving.
Three-pair base total windows: CLI 845.680 -> 848.426 million instructions,
Bowser 845.724 -> 848.443 million (+0.32% against main, including the preceding
module-lifetime change). Window faults: CLI 15,609 -> 15,642; Bowser
15,655 -> 15,639. Print Bowser window instructions: 137,758 -> 138,006.

ELF size audit, pre-change -> lane probe: file 64,513,984 -> 64,515,832 bytes;
executable sections 37,425,880 -> 37,425,752; rodata 9,783,424 -> 9,783,808.
Reduced resident data is not reduced executable file size.

## Correctness and handoff

- All five `engines::tests` pass: generated hashes match the embedded bytes,
  overlapping-store ownership/reload, first use, all engines and missing host.
- `check --lib --no-default-features` passes for the embedding configuration.
- Filtered `tier0-eval-expressions` corpus passes at threshold 2, both compiler
  optimization settings, with `FERROSCRIPT_CHECK_ENCODE=1`.
- `scripts/agents.py check --path .` and `git diff --check` pass.

Integrator Test262 selections: `built-ins/RegExp/prototype/test`,
`intl402/NumberFormat`, `built-ins/Temporal/Instant`,
`built-ins/String/prototype/normalize`. No checkpoint gates or Test262 run here.

Risk: a missing build-input dependency could stale a generated digest; all
four inputs are explicitly tracked and the hash/content test checks them.
Cache misses still compile the full embedded bytes. CLI print without engines
has no expected algorithmic improvement. Broader code locality and bootstrap
encoding work needs execution profiles; residency alone includes cold code.
Next: integrator gates, then investigate the remaining host text floor.
