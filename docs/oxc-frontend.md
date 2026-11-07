# Oxc frontend lane

Branch `agent/oxc-frontend`; original implementation `9b1cd1da`.
Merged `test262/trunk` at `38c6087a` in `f382322a` before this memory fix.

## Deliverable

Ordinary lazy script/page preparation, stub creation and first-use lowering
use checked oxc syntax and the engine catalog. Unsupported/contextual bodies
retain Boa fallbacks. Selection preserves mutable captures, global versus
expression recursion, Annex B cells, computed-key ownership, reflection and
strictness. Tier-0 retains its existing compact preparation path.

The merge combines trunk's class-name binding evidence with this lane's
ordinary global self-name proof. Tier-0 still avoids treating its weaker
parent-based marker as that proof. No unit format or runtime ABI changed in
this session; no additional cache identity bump is required for placement.

The remaining page RSS regression came from executable residency. With valid
private cached runtimes, `/proc/PID/smaps` samples showed anonymous memory
25,352 -> 25,344 KiB, executable RX residency 23,680 -> 25,792 KiB, and nearly
identical readonly data. Total executable text grew only about 91 KiB relative
to main. This points to text placement/fault-around rather than retained ASTs
or per-stub source copies. These are attribution snapshots, not peak metrics.
Initial diagnostics with incorrectly permissioned cache directories rebuilt
the runtime; those samples were discarded.

Refreshed `link/host-startup.ld` using the existing
`bench/tier0/host-text-profile.py`, the exact release CLI, a source-cold
cached-runtime page, and `perf record -e page-faults:u -c 1 -d`.
398 additional placement hints keep observed compiler/host functions together.
Unmatched symbols retain normal placement. This applies only to the existing
optimized Linux x86-64 CLI layout; no allocator or embedding policy changed.

## Measurements

Receipts, profiles, and logs: `target/oxc-memory/`. Reference executables are
`/data/ferro-agents/probes/{tier0_prepare,ferroscript}-main`, both `38c6087a`.
Builds used `scripts/agent-cargo.sh rustc --release`. CPU 18, one compiler/Rayon
thread, quick units, fixed runtime/engine caches seeded, source units cold.

Seven interleaved process samples with `tools/rss-measure.py` (preparation,
Bowser configuration) and an equivalent scratch wait4 harness for the CLI page:

| Workload | Peak RSS KiB, main -> lane | Process faults | User ms | Sys ms |
| --- | ---: | ---: | ---: | ---: |
| base preparation | 79,936 -> 81,432 (+1.87%) | 19,209 -> 19,188 | 127.44 -> 122.63 | 39.80 -> 40.77 |
| TypeScript preparation | 104,228 -> 106,108 (+1.80%) | 26,451 -> 26,466 | 206.61 -> 219.98 | 61.59 -> 53.55 |
| CLI page | 68,088 -> 69,136 (+1.54%) | 17,195 -> 17,127 | 246.18 -> 236.88 | 61.09 -> 59.61 |

Preparation RSS uses the supplied tool's minimum; faults and CPU use medians.
The interleaved page row uses medians for every metric and verifies output.
The standard e2e tool independently measured page RSS 68,496 -> 69,368 KiB
(+1.27%, five samples). Before refreshing placement, lane page RSS was
70,892 KiB (three-sample median). The different sample sets are not a precise
causal speed comparison. CPU times were noisy; no runtime speedup is claimed.

Seven-pair phase-window repeat with `bench/tier0/prepare-measure.py`,
`--events instructions:u,cycles:u,page-faults --phases total --details`:

| Workload/configuration | Window faults, main -> lane | Median cycles change |
| --- | ---: | ---: |
| base / CLI | 15,726 -> 15,675 (-0.32%) | +0.16% |
| base / Bowser | 15,673 -> 15,671 (-0.01%) | -0.26% |
| TypeScript / CLI | 19,938 -> 19,798 (-0.70%) | -0.10% |
| TypeScript / Bowser | 19,651 -> 19,649 (-0.01%) | +2.19% |

Instructions differ by less than 0.02%. An earlier three-pair TypeScript
Bowser cycle median was +12.6%; the seven-pair repeat above was +2.2%
(least +2.5%). Treat timing as noisy, not evidence of a speed improvement.
Both repeated process and phase-window faults meet the requested margin.

The placement update moves 1,818,198 bytes into the existing startup section:
combined `.text*` is 48,994,762 -> 48,994,720 bytes (-42 bytes). It adds no
runtime allocation, source copy, root, cache, host/Wasm crossing, or executable
operation. The preparation probe receives no linker-layout change.

## Correctness and cost audit

- Filtered encode-checked tier-0 corpus: `oxc-lazy-closures` and
  `oxc-class-name-scope`, threshold 2, both optimization settings: four cases,
  93 interpreter entries, 12 native compilations, zero failures.
- `recovery_fixtures_match_eager_with_real_stubs`: passes all five fixtures,
  both optimization settings and both batch sizes, including oxc closures.
- Release CLI page outputs match main in all measured runs.
- `scripts/agents.py check --path .` and `git diff --check` pass.
- No runner, adapter, gate, campaign/progress file, or agent script changed.

Oxc ASTs/semantic state remain compile-local. Ordinary full-script preparation
can retain the parse arena during lowering; whole-unit preparation explicitly
drops it before finishing. Candidate maps are consumed/released per script;
source registration and compact lazy descriptors retain their existing
ownership. Full parse/catalog construction, first-use reparsing and existing
source/data buffers remain costs. No new long-lived memory was introduced.

## Integrator handoff

Run lane-check/merge gates; no full checkpoint gates were run here.
Test262 directories for the original runtime change: `annexB/language`,
`language/statements/try`, `language/eval-code`, `built-ins/Function`,
`language/global-code`, `language/statements/function`,
`language/expressions/function`; include `language/expressions/class` and
`language/statements/class` for the merge's class-name evidence.

Risks: placement benefits depend on compiler/symbol layout and should be
refreshed after major compiler changes. Small-script probe RSS remains about
1.8 MiB higher than main (+5.4%); its process faults are lower. Large-script
preparation and page RSS meet the requested 2% margin in these samples, but
full gate confirmation belongs to the integrator. Ordinary non-tiered scripts
still need full oxc ASTs; contextual/module compatibility consumers retain Boa.
