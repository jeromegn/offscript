# Compact wire and executable lifetime

Branch `agent/prep-wall`; session starts with merge `e35fd3e0` of
`test262/trunk` (`76396f13`). The cache identity conflict is resolved with
`tier0-compact-link-wire-lib-fix-v108`. The v2 wire from `c44a7683` is already
on trunk; the dense link-name scratch from `87b94a74` remains on this branch.
No wire-format change is introduced by this session's library failure fix.

## Gate failure and fix

The reported 12 library failures share an executable-lifetime problem.
Concurrent Cargo builds can unlink the running test binary. `current_exe()`
then returns a pathname ending in ` (deleted)`: self-spawning fails with
ENOENT, and cache build identity returns None. Before replacement, reading
metadata through a replaced pathname can also identify the wrong build.

The initial library run reproduced this during a concurrent rebuild:
401 passed / 8 failed, including self-spawn ENOENT and missing cache names.
The controlled regression checks both original failures, then checks identity
and self-spawn after unlink and after creating an unrelated replacement file.
It also covers real executable filenames ending in ` (deleted)`.

Linux now reads metadata from `/proc/self/exe`, normalizes the kernel's deleted
suffix, and uses that link for test subprocesses. Other platforms retain the
existing pathname behavior. Immutable build tokens are computed once per
process with OnceLock: no repeated path resolution, metadata reads, formatting
or hashing. The bounded process-lifetime owner is two small strings; callers
still receive independent owned strings. Policy/environment suffixes remain
outside the cached tokens, so frontend and compiler settings remain distinct.

An instrumented base preparation comparison against the merged session parent
(same v2 wire) reduces readlink calls 10 -> 2 and statx calls 27 -> 19.
Other filtered stat calls remain 10. These are syscall counts, not timing
claims; the change cannot plausibly remove the remaining millisecond sys gap.
Probe `.text + .rodata`: 47,285,424 -> 47,285,296 bytes; CLI:
60,392,480 -> 60,398,816 bytes (+0.011%).

## Wire cost and measurements

Artifacts are under `target/prep-unlink/`. Release binaries were built through
`agent-cargo.sh rustc --release`; measurements use the shared CPU 19 flock,
one compiler/Rayon thread, and the requested tools. Supplied main symlinks
resolve to `41c09d51`, so main comparisons include inherited trunk changes;
they do not isolate this session's executable fix or the wire encoder.

Five Bowser preparation-window medians, supplied main / final:

| Source | Unit Wasm bytes | Instructions | Window faults |
| --- | ---: | ---: | ---: |
| base.js | 1,474,466 / 285,280 (-80.7%) | 853,245,857 / 867,455,611 (+1.67%) | 15,612 / 14,613 |
| typescript.js | 1,936,529 / 355,897 (-81.6%) | 1,297,074,150 / 1,315,617,938 (+1.43%) | 19,886 / 18,698 |

The fixed native shell remains 4,096 bytes. v2 uses signed byte-address deltas,
two kind bits and repeated-stride runs, preserving irregular/full-width/unaligned
records and v1 decoding. The runtime streams unit bytes into its existing data
copy with stack iterator state, no expanded relocation table, per-record
allocation or host crossing. Encoder passes count then write into the final
allocation. Dense name scratch is append-local and bounded by 1 MiB/eight
bytes per name, with a sparse fallback. Guest data remains uncompressed and
requires a realm-local mutable copy.

Seven-pair whole-process RSS/fault comparison, main / final:

| Source | Least RSS KiB | Median faults |
| --- | ---: | ---: |
| base.js | 73,520 / 71,792 | 19,169 / 18,153 |
| typescript.js | 98,752 / 96,380 | 26,455 / 25,232 |

RSS shifts remain near the stated host noise; no isolated RSS win is claimed.
Preparation, RSS and vs-QuickJS cohorts had mean sibling activity of 23.0%,
16.8% and 13.1%; their elapsed/CPU timing comparisons are not accepted.
The raw seven-run vs-QuickJS output records final / QuickJS:

| Case | Least RSS KiB | Faults | User ms | Sys ms |
| --- | ---: | ---: | ---: | ---: |
| base.js | 72,760 / 35,788 | 18,019 / 8,603 | 135.42 / 152.96 | 43.68 / 18.96 |
| typescript.js | 98,232 / 67,740 | 25,170 / 16,638 | 217.29 / 214.15 | 55.74 / 34.01 |
| page | 66,116 / 35,892 | 16,500 / 8,652 | 164.92 / 165.75 | 51.74 / 24.88 |

These CPU columns are retained as contaminated observations, not speedups.
A ten-minute retry required <=5.1% sibling activity before/during each
process and CPU time >=95% of elapsed time. It accepted only one sample in
each base cell; TypeScript main/final/QuickJS counts were 1/5/1 and page
counts 4/3/1. This incomplete cohort is discarded for timing claims; raw
samples remain in `quiet/results.json`. The sys-time target is not achieved.

## Validation and next step

- Full library suite: 409 passed, 0 failed, 18 ignored (169.08 s).
- Controlled unlink/replacement/self-spawn regression passes, including its
  child and grandchild; the full suite includes the wire/name regressions.
- Encode-checked threshold 2: 8 cases, 72 interpreter entries, 40 native
  compilations, zero failures; both compiler variants selected.
- Independent infinity: 8 cases, zero regressions, no below-threshold native
  compilation. Filters: `tier0-name-indices,tier0-linked-units.js,`
  `tier0-direct-tagged-templates.js,tier0-direct-regexp-literals.js`.
- `git diff --check` and `scripts/agents.py check --path .` pass.
- No checkpoint gates, full corpora or Test262 were run in this lane.

Integrator Test262 directories: `language/expressions/function`,
`language/statements/class`, `language/expressions/template-literal`.
The new fix concerns native-cache identity and test-process lifetime; the
library tests directly exercise it. Linux requires procfs for unlinked
executables; cache failure still falls back to compilation.

The QuickJS-plus-5ms sys target remains open. Unit wire size is no longer a
large byte owner. Next: fresh post-v2 fault attribution of packed guest data,
frontend scratch and fixed mappings; target the measured allocation/copy
owner before designing further wire compression. Preserve the correct v1/v2
fallbacks and avoid inferring RSS savings from allocation counts alone.
