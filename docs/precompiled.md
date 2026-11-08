# Precompiled lane handoff

Base: `e8e8765e` (`test262/trunk` merged at session start). One deliverable:
portable, opt-in runtime distributions. See [packaging/API instructions](precompiled-runtime.md).

## Implementation

- `precompile_runtimes(&Engine, out_dir, targets)` writes runtime Wasm/metadata,
  native runtime, fixed tier-0 shell/entries and all four optional engines.
- `precompile --out DIR --config cli|bowser --target baseline|x86-64-v2|x86-64-v3|native`.
  CLI means its actual 4 MiB heap; Bowser means the probe's 1 MiB config.
  The probe's `cli` config uses 8 MiB and requires its own API-produced variant.
- API override, environment override, then executable-adjacent discovery.
  Every ancestor/file is checked through no-follow descriptors; only root/current
  user ownership without group/world write is accepted. No consumer writes,
  timestamp updates, eviction or native copies in the distribution directory.
- Portable source/target/semantic-feature identity replaces executable metadata
  only for packages. Existing private-cache identities and unit format stay intact.
  A bounded index handles CPU/config variants; Wasmtime rejects incompatible code.
- Optional `embed-precompiled-runtimes`: build.rs runs an exact-source bootstrap
  CLI. Single-file native loads use anonymous copies; directory loads stay mapped.
- Lookup/index lifetime is one process, at most 128 keys/eight candidates each;
  no new Module/Engine roots. Hits also skip private-cache initialization.

## Measurements

CPU 14 held with the host lock; three runs, empty user caches, one compiler/Rayon
thread. OS page cache was not dropped. RSS/private are KiB converted to MiB;
private is sampled every 2 ms from smaps (Private_Clean + Private_Dirty +
Private_Hugetlb), so it is a sampled lower bound and includes unshared clean pages.
Cold/embedded rows use medians of per-run peaks; warm RSS uses the minimum.
Reference binaries are `/data/ferro-agents/probes/*-main` (currently `92eb6800`).
Candidate binaries use release settings (O3, thin LTO), with test262-cache enabled
by the required build wrapper. The reference predates this branch's trunk base.

| Cold startup, all optional engines | Wall ms | Peak RSS MiB | Private MiB | Minor faults |
| --- | ---: | ---: | ---: | ---: |
| CLI reference | 5,783 | 252.1 | 250.0 | 65,556 |
| CLI candidate, no package | 5,774 | 251.0 | 248.9 | 65,925 |
| CLI candidate, baseline package | 30.5 | 48.0 | 44.8 | 3,669 |
| Bowser reference | 4,516 | 260.2 | 258.1 | 69,316 |
| Bowser candidate, no package | 4,639 | 260.9 | 258.7 | 69,385 |
| Bowser candidate, baseline package | 27.7 | 37.2 | 34.6 | 2,835 |

These are complete startup/execute runs, not just the native mapping time.
CLI executes a script using every optional engine; Bowser runs the same engine
script through the prepare probe with `PROBE_RUN=1`. Normalization uses decomposed
Unicode: ASCII alone bypasses that engine. Compare candidate with/without the package to isolate this change.
Cold CPU/wall variation versus the older reference is not a default-path win.

Two simultaneous packaged CLI processes had 8,236/8,228 KiB of resident `.cwasm`
pages, 4,166/4,158 KiB PSS, and 8,140 KiB Shared_Clean each. This verifies actual
file-backed sharing, rather than inferring it from allocation counts.

Warm source preparation (`prepare-measure.py`, total window), Bowser:

| Source | Reference/candidate instructions | Reference/candidate RSS MiB | Minor faults |
| --- | ---: | ---: | ---: |
| base.js | 0.9194G / 0.9236G (+0.45%) | 61.8 / 59.7 | 10,868 / 10,721 |
| typescript.js | 1.3865G / 1.3886G (+0.15%) | 85.3 / 84.8 | 18,880 / 18,971 |

RSS differences are under the host's stated 3 MiB noise floor. Wall/CPU samples
were noisy on the shared host; instruction counts are the stronger comparison.
The RSS helper must receive an **absolute** work directory: a relative directory
sets an unusable relative cache and accidentally measures cold compilation.

`vs-quickjs.py`, same locked CPU, three runs, ordinary defaults:

| Workload | Ferro / QuickJS wall s | Ferro / QuickJS RSS MiB |
| --- | ---: | ---: |
| base preparation | 0.189 / 0.216 | 63.5 / 34.9 |
| TypeScript preparation | 0.311 / 0.334 | 87.0 / 66.2 |
| page | 0.217 / 0.248 | 66.2 / 35.1 |

The existing warm RSS gap remains. This deliverable removes first-run runtime
compilation; it does not eliminate guest heap/registry/preparation memory.

Single-file feature: built successfully, including build.rs's CLI/baseline producer.
Same-profile comparison (agent test262/O2 profile, three locked-CPU runs):

| Packaging | Binary MiB | Startup ms | Peak RSS MiB | Private MiB | Faults |
| --- | ---: | ---: | ---: | ---: | ---: |
| no artifacts | 108.6 | 7,887 | 259.2 | 256.9 | 77,981 |
| external CLI package | 108.6 | 36.9 | 56.0 | 53.0 | 4,107 |
| embedded CLI package | 126.3 | 47.4 | 79.1 | 77.2 | 8,285 |

Embedding adds 18,505,152 bytes (17.65 MiB), about 23 MiB RSS/24 MiB private versus
external mapping. The CLI-only distribution is 18,487,668 bytes; CLI + Bowser is
30,575,400 bytes. Release CLI is 88,096,488 bytes (reference 87,530,440;
that older reference also excludes intervening trunk changes). Prefer the directory;
embedding's copied native images/owned metadata cost more memory. These size/startup
comparisons use matching O2 profiles, separately from the release rows above.

## Correctness and handoff

- Three focused unit tests passed: full CLI/Bowser producer/load round trips,
  all optional modules and fixed entries, baseline/native compatibility, bounded
  indexes, and rejected config/header/permissions/symlinks.
- Relocated executable + adjacent package: expected output from all engines,
  no diagnostic and **zero** runtime-native files written to a fresh user cache.
- Wrong heap config, corrupted native header, writable file and writable directory:
  expected output and clean fallback. Wasm compilation with/without packaged
  metadata produced identical 6,123-byte units, including the embedded metadata path.
- Filtered `tier0-eval-expressions.js`: encode-checked tier-0 corpus at threshold 2
  and independently linked corpus at inf both passed (both JS option settings).
- Test262: `built-ins/RegExp/prototype/test` and
  `built-ins/String/prototype/normalize`, **118/118** variants in each of the
  unoptimized and optimized selections.
- Embedded Unicode smoke: correct output, no diagnostic/runtime cache writes.
- Full corpora/checkpoint gates intentionally left to the integrator.

Integration selections above exercise the runtime engines without a full corpus.
For wider packaging coverage add Intl/NumberFormat and Temporal/Now. Publishing
invocations must be serialized; use a fresh staging directory per source build.
Install root-owned files as 0644 and directories without group/world write.
The Unix no-follow trust model deliberately rejects symlinked ancestry and `..`.
Cross-architecture/OS production is not exposed by the CLI; use the matching
host platform. Baseline works on x86-64-v2 and base aarch64; other architectures
currently require `native`. Unknown configs/CPUs always fall back.

Next: integrator lane-check/merge gates, then Bowser packages using its **own**
Engine config through the API. Prefer the mapped directory for browser processes;
embedded code copies and metadata decoding retain more private memory.
