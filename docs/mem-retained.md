# Retained-memory lane: repair the layout gate

Session baseline: `0e9da0a6`, the required merge of `test262/trunk`.
The integrator rejected `4633b8af` because
`lazy::tests::lazy_coalesce_layout_accounting` failed. This follow-up repairs
that test; it makes no production-code or artifact-format change.

## Gate failure and repair

The coalescing test compares `Program` against a local pre-coalescing layout.
The source-lifetime change added `ProgramSources` to `Program`, but omitted it
from that local comparison. Its one-vector ownership cost therefore consumed
more than the test's one-alignment-unit allowance for batching flags.

Include the same source-lifetime field in the comparison layout. This preserves
the existing allowance and continues to catch unexpected coalescing overhead.
It does not hide the source-ownership cost by increasing that allowance.
The production source hold, its retained-capacity accounting, and its drop
behavior remain as shipped in `4633b8af`. No allocation, copy, conversion,
cache, runtime identity or descriptor format changes in this follow-up.

## Private-memory attribution already measured

The previous session's matched release-equivalent glibc Bowser probes are in
`target/private-session/`; compilation is excluded. These are prior measurements,
not new performance claims for this test-only repair.

Print output, physical private dirty in KiB (control / source-release build):

| Mapping | Control | Source-release build |
| --- | ---: | ---: |
| Principal malloc arena | 1,864 | 1,876 |
| Guest memory | 460 | 460 |
| Executable private pages | 676 | 676 |
| Other mappings | 436 | 432 |
| Total | 3,436 | 3,444 |
| Owned runtime image | 0 | 0 |

Logical usable malloc is 1,804,496 / 1,804,760 bytes; arena free capacity is
270,368 / 269,648 bytes. These overlap physical totals and must not be added.
Another `malloc_trim(0)` releases no pages. The probe already uses metadata-only
`RuntimePreparation`. Repeating either proposed change would not improve it.

Live malloc owners at print output: native module metadata 548,376 bytes;
native type registry 482,576; manifest 367,672; instance VMContexts 157,552;
runtime name index 47,896; other Wasmtime 89,344; other host 111,112.
The instrumented startup phase snapshots reached 3,472 KiB private dirty at
32,700 KiB RSS; malloc peak was only 8,872 bytes above output live storage.
This does not rule out transient direct mappings between snapshots.

The source-release change removed a 2,662,400-byte malloc mapping after base.js
teardown. Across three matched runs, paired private-dirty savings were
1,604–2,784 KiB (median 2,036 KiB). Base preparation peak was unchanged.
Final seven-run candidate / QuickJS-NG results (wall seconds, peak MiB): print
.013/.002, 31.2/3.5; base .122/.155, 58.8/35.0; TS .205/.241, 81.8/66.2;
CLI page .159/.167, 65.1/35.1. Floor targets remain unmet.

## Validation and handoff

Focused validation: `lazy::tests::lazy_coalesce` passes 4/4 and
`source_ownership_tests` passes 5/5. The layout reports 200 -> 200 bytes,
with `LazyOptions` at 88 bytes. `scripts/agents.py check --path .` and
`git diff --check` pass. Logs: `target/private-followup/`. An initial filter
placed before `--` was dropped by the wrapper; that unfiltered library run
was interrupted and replaced by the focused selections above.
No checkpoint gates, full corpora or full Test262 are run in this session.
The repair is confined to an existing Rust layout test, so no new runtime
benchmark or Test262 run is needed to isolate its effect.
For integrator coverage of the source-release commit, select Test262
`built-ins/Function/prototype/toString` (previously 160/160 variants at both
settings, including `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`).

Next larger lever: profile the live allocations pinning the post-idle malloc
arena (about 4.6 MiB resident against 0.63 MiB allocated after source release;
extra trim was ineffective). Startup native metadata/type storage accounts
for about 1 MiB of live heap. Establish a CPU-neutral storage change before
implementation; do not trade preparation CPU for savings below 1 MiB.
Optional engines and fixed entry templates remain resident for process life.
