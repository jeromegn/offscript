# Test262 CI

`.github/workflows/test262.yml` runs a cap-1 stratified sample on every branch
push. It can also be started manually or called by another workflow. Manual
runs default to the full pinned inventory; choose `sample` for one deterministic
member of each category/negative-phase stratum. A reusable workflow caller may
pass `mode` as `full` or `sample`.

The workflow prepares and verifies the pinned Test262 archive and inventory,
builds one Ferro CLI with the dedicated `test262` Cargo profile, then shares
that exact binary with all workers. Full runs use 64 deterministic file shards,
each with two Test262 workers, a 90 second process timeout, and eight shards
running concurrently. Module loading and unsupported host hooks remain
classified as adapter blockers. QuickJS is never run.

Every shard uploads its structured results and the exact runner, selection,
pin, and grouping snapshots needed for provenance checks. The independent
`scripts/test262-report.py` verifies those files against the inventory manifest,
the pinned suite/harness, and the shared binary hash. It does not invoke the
runner to fill missing work. A missing, corrupt, partial, or inconsistent
shard produces an `INCOMPLETE` summary and a failing aggregate job; verified
status counts and missing denominators remain available as artifacts and in
the GitHub job summary. If inventory preparation or compilation fails, the
workflow emits an incomplete report with no pass-rate claim. Reports label the
selection as either a full pinned inventory or a cap-1 sample; sample results
are not described as a full-suite pass rate.

Workers reuse the prepared manifest's hashed inventory and selection. They
still verify and extract the pinned archive, confirm the manifest's runner,
pin, grouping, selection, and inventory snapshots, and verify the selected
test sources and extracted harness hashes. This skips repeated Test262 frontmatter parsing and inventory
construction in every shard while preserving the aggregate's independent
manifest and shard checks.

Each shard also opts into a Wasmtime Cranelift compilation cache. The runner
creates a fresh mode-0700 directory under `RUNNER_TEMP` and removes it after
all workers finish. The cache uses one fixed-capacity 256 MiB sparse slot file,
shared by that shard's worker processes; it is never restored from an artifact
or uploaded. Full keys, bounded payload lengths, checksums, and cross-process
file locks make collisions, corrupt entries, and interrupted writes cache
misses. Cache hits and misses do not change conformance outcomes. If cache
initialization or path validation fails, the binary logs that caching is
disabled and runs the test without it. Failure to create the private temp
directory follows the same path, with the diagnostic retained in each
per-process stderr result. The implementation is compiled only into the CI
binary; ordinary builds and the CLI leave caching disabled. Cache files contain
serialized native compiler artifacts, so the workflow does not reuse them
across jobs or trust external cache inputs.
The shard report records that caching was requested, and its result rows retain
the per-process stderr diagnostics and counters. The aggregate does not record
whether every cache initialization succeeded, so it makes no cache activation
or speedup claim.

Push runs automatically select the newest successful push run on the same
branch whose commit is a verified ancestor and whose summary artifact is
available. This can fall back past a parent commit whose run is still queued or
running. The report shows the selected commit and workflow run ID. For a manual
or reusable run, supply an earlier workflow run ID in `baseline_run_id`. The
report only computes deltas when the pinned suite, archive, selection, adapter,
harness, scopes, seed, and timeout match. An unavailable or incompatible
baseline is reported as not comparable. Shard, input, and binary artifacts are
retained for 7 days; summary reports are kept for 90 days.

The 64-shard full suite is a substantial hosted workload. A previous 559-variant
sample ran about 8.1 times faster with the named profile and produced identical
statuses, but that sample is not a precise full-suite runtime estimate. Full
runs remain manual; review actual minutes and shard balance before considering
an automatic full-suite cadence.

The hosted build uses one Cargo job and disables incremental compilation to
limit peak memory. On the project host, that configuration completed a clean
named-profile build in 10m06s under a 7 GiB, no-swap memory cap, then ran the
matched 15-variant check in 21.96s with unchanged outcomes. This is local
measurement, not a measurement of GitHub-hosted runner memory or build time.
