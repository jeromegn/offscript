# Release classic-script reflection sources with their program

Control: `ade0590e`, after the required merge of `test262/trunk`.
This is a retained-source win, not a startup-floor win. Optional engines and
fixed entry templates keep their existing process-lifetime ownership.

## Attribute private memory first

Matched release-equivalent Bowser probes, warmed runtime caches, glibc, CPU 15
under `/data/ferro-agents/tools/.measure-cpu-15.lock`. Scratch, allocation
histograms, stacks, smaps and measurement scripts: `target/private-session/`.
All builds used `scripts/agent-cargo.sh`; optimized measurements used the
`test262` profile with opt-level 3 for all packages, thin LTO and release
assertion/overflow settings. Compilation is excluded from runtime memory.

A malloc interposer counts usable bytes, allocation traffic and `mallinfo2`;
it snapshots smaps at output, after three seconds idle, and at teardown.
A separate stack profiler identifies live allocation owners. These diagnostics
are excluded from CPU/RSS benchmarks. Malloc accounting includes glibc's large
mmapped allocations, but excludes Wasmtime's direct mappings.

One matched print(0) output pair, physical private-dirty KiB:

| Mapping | Control | Candidate |
| --- | ---: | ---: |
| Principal malloc arena | 1,864 | 1,876 |
| Guest memory | 460 | 460 |
| Executable private pages | 676 | 676 |
| Other mappings | 436 | 432 |
| Total | **3,436** | **3,444** |
| Owned runtime Wasm image | 0 | 0 |

Logical usable malloc storage is 1,804,496 / 1,804,760 B; free arena capacity
is 270,368 / 269,648 B. These overlap the physical mapping totals; do not add
them. Extra `malloc_trim(0)` after the existing idle release frees no pages.
The probe already uses `RuntimePreparation`, without an owned runtime image.

The control's 148 instrumented startup phase checkpoints reach **3,472 KiB
private dirty at 32,700 KiB RSS**. Whole-process malloc peak is 1,813,440 B,
only 8,872 B above output live storage. The large seed-preparation RSS rise
is predominantly clean file-backed pages, not a measured 10 MiB malloc spike.
These are phase snapshots, not a continuous private-memory high-water mark;
short-lived direct mappings between checkpoints are not ruled out.

Live malloc stacks at print output (usable bytes): native module metadata
548,376; native type registry 482,576; runtime manifest 367,672; instance
VMContexts 157,552; runtime name index 47,896; other Wasmtime 89,344; other host
111,112. Sum: 1,804,528 B. Moving another small metadata field cannot by itself
reach the 2 MiB private-dirty goal. Production CLI jemalloc statistics are
compiled out; its smaps are saved, but no resident-minus-allocated CLI claim
is made from the glibc profile.

## Ownership change

The embedding wrapper discarded `DynamicUnit.sources` while constructing a
`LazyScriptUnit`. Ordinary `HeldScript::drop` deliberately makes registrations
permanent for portable artifacts. Consequently, discarded classic-script
preparations left reflected source in the process registry (bounded at 64 MiB).
After base.js teardown, its **2,662,400-byte malloc mapping** remained live.

Transfer those existing holds into `ProgramSources` on the shared lazy
`Program`; its destructor releases them. Prepared units, bound views, linked
stores and background requests already own the program through `Arc`, so a
single source lifetime covers all of them. Bound views keep the original
program. No source buffer is copied, and fresh compilation adds no allocation
for this ownership transfer. Host `Program` gains a 24-byte vector field and
keeps the existing hold vector until its last owner drops; retained-byte
accounting includes that vector's capacity.

Restoration registers source inside a transient scope and attaches the holds
to the decoded program. Invalid restoration releases its temporary registration.
Cache hits still share an eligible owned snapshot's source instead of copying
it, without first making its registration permanent. Restoration adds the small
hold vector. Explicit ordinary/permanent registrations retain their old behavior.
The unit/descriptor wire formats and cache identities are unchanged.

## Retention results

Three matched base.js runs, after teardown plus three seconds idle:

| Metric | Control | Candidate |
| --- | ---: | ---: |
| Private dirty, KiB | 8,532 / 8,352 / 7,736 | 5,748 / 6,748 / 5,700 |
| Median usable live malloc, B | 3,284,176 | 621,552 |
| Source malloc mapping, B | 2,662,400 | 0 |

Private-dirty paired savings are **1,604–2,784 KiB** (median **2,036 KiB**).
The medians of the two groups fall 8,352 -> 5,748 KiB. Allocation placement
changes physical arena occupancy; the disappearing source mapping and roughly
2.54 MiB logical live-byte saving are consistent across all three runs.

The first pair's physical split is malloc arena 4,916 -> 4,736 KiB, source
mapping 2,600 -> 0 KiB, executable private 652 -> 652 KiB, other 364 -> 360 KiB.
Arena allocated chunks remain about 647 KiB, while logical free arena capacity
is 16.57 / 16.07 MB. Much of that capacity is already nonresident; additional
trim releases no pages. Remaining resident fragmentation is a separate cost.

During preparation the program legitimately owns its source. Output live
malloc stays about 16.96 MB and malloc peak about 27.63 MB. No base peak-private
saving is claimed. Print output remains about 3,444 KiB private dirty; neither
the 25 MiB peak-RSS target nor the 2 MiB private-dirty floor target is met.

## CPU, RSS and correctness

The final build was reprofiled: print output private dirty is 3,444 KiB;
base teardown private dirty is 6,736 KiB, usable live malloc 621,376 B and
large malloc mappings zero. Its source-release result matches the repeats.

Five final preparation pairs on CPU 14: Bowser base instructions
884.710M -> 884.606M, TS 1,342.998M -> 1,342.927M (within 0.02%). Timings vary:
one TS phase window was 175.521 -> 181.661 ms (+3.5%); the earlier seven-pair
CPU-15 window was 167.905 -> 166.978 ms. No preparation CPU win is claimed.
Thirty-one randomized whole-process pairs on CPU 14 give median CPU ms:
print **12.848 / 12.073**, base **132.785 / 130.974**, TS **221.331 / 217.598**.
Median paired deltas are -0.488 / -0.368 / -2.282 ms. These repeats show no
whole-process CPU regression; phase timing remains sensitive to the window.

Five final RSS pairs, least peak KiB: print 31,816 / 30,156; base
61,728 / 60,040; TS 85,332 / 83,128. Earlier seven-pair TS peaks went in the
opposite direction. No peak-RSS saving is claimed. Final ELF sizes are recorded
under `target/private-session/`; changes are well below the 2% output budget.

Final seven-run `vs-quickjs.py`, candidate / QuickJS-NG wall seconds and peak
MiB: print .013/.002 and 31.2/3.5; base .122/.155 and 58.8/35.0; TS .205/.241
and 81.8/66.2; CLI page .159/.167 and 65.1/35.1. Supplied-main comparisons are
in `prep-v-main/`, `rss-v-main.*` and `vsq-main/`; main resolves to `ade0590e`.
A common ~2.1% preparation-instruction excess against that binary is already
present in the matched control; only the controlled pair isolates this change.
Compilation times were not compared. Production binary size stays essentially
unchanged; this is not evidence about compiler peak memory.

Focused ownership tests cover canceled direct/native preparation, duplicate
owners, restored metadata, failed restoration, Unicode and snapshot aliasing.
Two-store tests execute reflection after dropping the prepared unit, drop
stores independently, and check registration disappears after the last owner.
Existing restored-descriptor, cache/promotion, legacy permanent-registration
and registry-eviction tests pass. Test262 **built-ins/Function/prototype/toString**
passes **160/160 variants at both settings**, including
`FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`. Use that directory for lane-check.
No checkpoint gates, full corpora or full Test262 were run.

Next: profile the live allocations pinning the post-idle malloc arena. After
source release it still has about 4.6 MiB resident against about 0.63 MiB
allocated chunks; another trim is ineffective. The startup floor separately
needs a larger native metadata/type-storage change; those owners account for
about 1.0 MiB of the 1.72 MiB live heap. Engine/template eviction is not proposed.
