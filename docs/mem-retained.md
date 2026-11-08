# Retained-memory lane: isolate fixed-entry cache corruption coverage

Baseline: `4e697cf7`; required `git merge test262/trunk` was already up to date.
This session fixes the reported library gate failure before further memory work.
No production code, allocator policy, cache format, engine lifetime, or fixed-entry
lifetime changes. The private-memory targets remain unmet.

## Gate repair

The gate reported only the failing test name,
`units::script_record::tests::fixed_entry_wasm_cache_loads_and_repairs_corruption`;
its log contains no panic detail. The test corrupted the default shared runtime
cache while other library tests generated the same entries and exercised its
48-file eviction bound. Either concurrent regeneration or eviction can invalidate
the test's assumptions. A precompiled distribution can also bypass that cache.
The log alone does not prove which interference caused this particular failure.

Run the existing production-path test in a child process with a process-specific
cache under this worktree's `target/`. Remove the Test262 cache override and point
the child's precompiled lookup at an absent directory. This avoids changing the
parent's environment or process-wide package lookup. Unix now requires a writable
cache instead of silently skipping coverage. Keep the existing hit/corruption
assertions and additionally require the repaired file to replay without encoding.
The child cache is removed on completion. There is no production-path allocation,
copy, lookup, or retained root added by this test-only change.

## Validation

The focused cache test passes once, then in three concurrent wrapper invocations
(all four parent/child pairs pass; child test bodies take 0.97–1.10 s).
Command: `scripts/agent-cargo.sh test --lib -- fixed_entry_wasm_cache_loads_and_repairs_corruption --nocapture`.
`git diff --check` and `scripts/agents.py check --path .` pass.
Receipts: `target/cache-repair/focused.log`, `repeat-{1,2,3}.log`,
`agents-check.log`.
No checkpoint gates, full corpora, or full Test262 are run by this lane.
No new Test262 directory is required for a test-isolation-only change.
For continued runtime semantics coverage, the prior selection is
`built-ins/Function/prototype/toString`.

## Private-memory attribution carried forward

Previous clean-control observations (not new measurements of this patch), KiB:

| Owner | print output | print teardown/idle | base teardown/idle |
| --- | ---: | ---: | ---: |
| Principal malloc arena | 1,872 | 1,012 | 5,352 |
| Guest Wasm memory | 460 | 0 | 0 |
| Executable private pages | 672 | 672 | 672 |
| Other mappings | 436 | 340 | 340 |
| Total private dirty | 3,440 | 2,024 | 6,364 |
| Owned runtime image | 0 | 0 | 0 |

At print output, usable live malloc was 1,804,696 bytes and arena free capacity
273,328 bytes. After teardown: 621,592 live and 1,431,024 free. Base teardown:
621,432 live and 16,029,424 free. Logical free capacity is not physical residency.
A separate intrusive stack capture attributed about 622 KB live after teardown:
manifest 368 KB, native type registry 99 KB, native module metadata 81 KB,
runtime-name index 48 KB, other host/Wasmtime 26 KB. Earlier startup snapshots
reached 3,440 KiB private dirty at 32,356 KiB RSS. These do not exclude brief
mappings between snapshots; peak-minus-exit RSS is not all private startup heap.
The probe already uses RuntimePreparation, so no owned runtime image remains.

An extra `malloc_trim(0)` released no more pages. The previous disposable-cleanup-
thread experiment changed base teardown/idle median private dirty from 6,364 to
6,404 KiB and was rejected. Disabling tcache or lowering the mmap threshold
changed placement and retention, but neither is a demonstrated default-path fix.
Earlier detailed receipts remain in `target/private-current/`.

## Next step

After the integrator verifies this repair, attribute allocator chunk boundaries
and free-bin placement around long-lived startup metadata. Investigate isolating
burst preparation storage from long-lived metadata while preserving pool
ownership and avoiding output copies. Do not repeat trim-only or owned-image
changes. Keep optional engines and fixed entries resident for process lifetime.
Require CPU-neutrality for savings below 1 MiB. No performance or memory win is
claimed for this test-only handoff, and no new benchmark comparison is warranted.
