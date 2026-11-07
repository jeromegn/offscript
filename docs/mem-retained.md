# Cached-runtime reads and the bootstrap launch race

Branch `agent/mem-retained`; opening trunk merge: `db0df587`.
`670ed752` is the separate initializer repair; `0b07942e` remains intact.
This session explains the benchmark failure and adds a bounded stress tool.

## Failure explanation

The original measurement started the CLI before its release build and copy
finished. It launched `taskset`, which then tried to execute an unpublished
`target/runtime-read/cli-final`. The harness suppressed stderr and reported
only a generic nonzero child status. It did not preserve the original exit
status, so status 127 is a reproduced control result, not a recovered status.

Original filesystem timestamps, local time on November 6, 2026:

| Event | Time |
| --- | --- |
| Harness writes `final-vsq/engines.js` | 23:05:09.211464499 |
| Failure traceback finishes in `measure-final.log` | 23:05:09.243348566 |
| Release build log finishes | 23:05:09.328347794 |
| `cli-final` inode is created | 23:05:09.379347331 |
| `cli-final` copy finishes | 23:05:09.425346914 |
| Later standalone retry creates `cli-seed/runtimes` | 23:05:42.956042382 |

Thus the failure preceded build completion by 85 ms and executable publication
by 136 ms. No CLI cache directory existed at the failed launch. A missing
executable behind the same `taskset` wrapper reproduces status 127 and
`taskset: failed to execute ...: No such file or directory`. This also explains
why the standalone retry and complete subsequent harness run succeeded.
There was no matching OOM/crash journal entry. Original timestamps and the
captured control are in `target/bootstrap/{original-timeline.txt,
missing-binary-control.json}`. The original stderr cannot be recovered.

The rebuilt held CLI has SHA-256
`d2380b58677966cc8362dd540e0bab1cce235337253f2913fa6fe4631c574b03`,
identical to the executable now at the original failed path. The exact parent
(`670ed752`) was rebuilt separately; its SHA-256 is
`95d480046a724d6cb7b78e5e8c8a0c862bd99e2c28cdbcf7d2508bfe72ea622c`.
All builds used `scripts/agent-cargo.sh rustc --release` and completed before
copies were supplied to stress workers.

## Bootstrap repetitions

All 3,200 invocations passed; none produced stderr. Counts below are
failures / invocations. Receipts are under `target/bootstrap/`.

| Fixture | Parent cold | Parent warm | Held cold | Held warm |
| --- | ---: | ---: | ---: | ---: |
| Isolated print | 0 / 300 | 0 / 300 | 0 / 300 | 0 / 300 |
| Isolated engines | 0 / 300 | 0 / 300 | 0 / 300 | 0 / 300 |
| Shared-cache engines | 0 / 200 | 0 / 200 | 0 / 200 | 0 / 200 |

Before: one harness launch failed during binary publication. After awaiting
publication: zero failures in 3,200 actual CLI invocations. This does not
represent a runtime bug fixed by changing cached-file reads.

Each isolated pair uses a fresh absolute `FERROSCRIPT_CACHE_DIR`, then reruns
against that cache. Both stdout and stderr and child exit/signal status are
captured; success requires exact `0\n` output. The engine fixture is the
original harness script: RegExp, Intl.NumberFormat, Temporal.Now.instant,
String.normalize, then print. Shared-cache rounds launch four processes into
one fresh cache, then four warm readers. These are correctness stress runs on
the ordinary build/test CPU set, not performance samples.

`bench/tier0/bootstrap-stress.py` makes this reproducible. It rejects a missing
CLI before launching or creating cache state, records a streaming SHA-256 and
file identity before/after the run, and fails if the executable changes.
Each pair has an isolated cache, deleted after its warm run; queued work and
completed-result retention are bounded by `--jobs`. Receipts retain stdout,
stderr, status, timeout, and native-cache availability. A native cache must
exist for a run to pass, so an unavailable cache cannot silently masquerade
as a warm run. Real print/engine runs and injected exit-7, timeout and missing
binary, changed-binary and removed-binary controls validate the helper.

Build and publish the CLI **before** starting a measurement; await the build
and finish the copy. A copy to a temporary sibling followed by rename can
publish an executable atomically when other processes may launch it.
For example, after a completed release build:

```sh
cp target/release/ferroscript target/bootstrap/cli-ready
python3 bench/tier0/bootstrap-stress.py \
  --cli target/bootstrap/cli-ready --work target/bootstrap/new-print \
  --repetitions 300 --jobs 2 --cpus 0,1,4-17,20-31
```

Use a new work directory for each run; add `--fixture engines` for the original
engine seed. No runner, adapter, gate, agent script or external harness changed.

## Retained runtime change and measured cost

`0b07942e` reads owned runtime bytes directly into spare Vec capacity with
positional I/O, retries interruption/short reads, rejects EOF, then checks the
existing checksum. Metadata-only reads keep the mapped path. Independent
public mutable Wasm bytes, atomic cache publication, replacement/eviction
ownership, and format identity are unchanged. The ordinary CLI compiler uses
metadata-only views; cold builds keep their original owned bytes.

The previous session's isolated measurements established modest process-fault
savings, not a peak-RSS win: print 2,167 -> 2,137 faults and base
19,134 -> 19,108 (nine pairs, CPU 18). Least peak KiB was mixed:
print 32,324 -> 32,468; base 78,388 -> 78,284. Instructions fell only 0.087%
for print; no speedup was established. Avoided user-space mapping/copy faults
mostly became kernel I/O destination faults. The required Vec and checksum
scan remain, with one allocation/read normally and extra reads on interruption
or partial progress. There are no new retained roots or unbounded caches.

Fresh merged-build measurements used the supplied main binaries, with
identities preserved in `target/bootstrap/measurement-binaries.json`. All own
builds/tests/stress workers finished first; CPU 18/19 measurements held the
host flock. RSS tool: nine pairs, main -> lane least KiB / median faults:
print 35,052 -> 35,784 / 2,175 -> 2,097; base 81,416 -> 81,180 /
19,136 -> 19,078; TypeScript 105,600 -> 103,676 / 26,437 -> 26,413.
These include trunk changes and do not isolate the owned-read change.
`prepare-measure.py`, three pairs: Bowser base total instructions
845.651M -> 848.459M; QuickJS compile-only 1,587.876M.

`vs-quickjs.py`, seven runs on each CPU, CPU 19 repeat below. Wall medians,
least RSS MiB, median process faults; receipts in `target/bootstrap/vsq*`:

| Workload | F / Q wall s | F / Q RSS MiB | F / Q faults |
| --- | ---: | ---: | ---: |
| print preparation | .012 / .002 | 34.8 / 14.6 | 2,083 / 233 |
| base preparation | .156 / .149 | 79.7 / 35.0 | 19,045 / 8,603 |
| TypeScript preparation | .234 / .229 | 103.9 / 66.2 | 26,266 / 16,638 |
| page | .232 / .227 | 65.8 / 35.1 | 17,077 / 8,653 |

CPU 18 page was .179 / .231 s; timing is noisy, so no speedup is claimed.
RSS remains mixed. Both fresh harness bootstraps succeeded.

Checks: the three focused cache units pass (owned/truncated reads,
replacement/eviction, public/metadata request ordering). Test262
`language/statements/debugger` passes 4/4 in both unoptimized and optimized
settings. Helper controls, Python syntax, diff checks and agent checks pass.
The mistakenly unfiltered library run was stopped; no full-suite result is
claimed. Filters for `agent-cargo.sh test` must follow `--`.
Integrator selection: `language/statements/debugger`; the separately landing
initializer repair also has `language/expressions/delete` coverage.
The original launch status was lost; the publication chronology plus the
status-127 control explains the false alarm. No cached-read repair or revert
is needed. Existing unsafe owned-buffer initialization remains the runtime
risk covered by the focused tests; the diagnostic helper changes no runtime
semantics.

Next: startup module/type decoding. Earlier attribution assigned decoding 61
faulting malloc pages, type registration 50, and function refs 55. These tables
are materialized and canonicalized for engine ownership; compacting them needs
separate small/large/concurrent validation. This session changes none of them.
