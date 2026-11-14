# Startup faults, round 2

Base `a7789ecf`; branch `agent/startup-faults`. No startup-build/study branch
was merged. This base already contains encoded descriptors, source identity,
CLI fast exit, mapped name indexes and the web-platform built-ins. The full 51-visit
optimization cohort uses the release CLI at `d780bbe3`. After merging
origin/main (console and fetch-policy changes) at `8a942323`, a fresh release
CLI confirms the effects in nine visits per arm below. The owned-
fallback fix only changes failed/unsupported mapping paths. A final host-page-
size retention-bound refinement is equivalent on this 4 KiB host; the focused
two-Store test and lib/CLI reruns cover it. All builds used
`scripts/agent-cargo.sh`; no Test262 suite, stash or push was used.

The changes avoid unused native property-site writes, anonymous link-header
read buffers and per-name copies. They keep source identity checks and stable
owned descriptor/source bytes. Bulk header prefaulting remains opt-in.

## Measurement and cache state

Linux 7.3.0, x86-64, 32 logical CPUs, 64 GiB RAM; `perf_event_paranoid=1`,
`kptr_restrict=0`. Target CPU 3; control/sampling CPU 15, analysis CPU 14. A
quiet window requires three 250 ms samples with host busy below 20% and CPUs
3/19 below 12%; timed blocks above 22% host busy are discarded. Job order is
shuffled within each paired block. There are 51 visits per main arm and 31
per retained-Module arm, with timing, counters and RSS in separate passes.
The steady-state guard uses seven visits. Repetitions are warm executions,
not compilations. Release debug assertions are disabled.

Each program/mode/cohort has a private 0700 cache, with two discarded visits
per arm. Ordinary warm-up proved insufficient: native artifact copies had
different file fault-around behavior. The final cohorts first fsync and evict
only their private cache files with FADV_DONTNEED, read them fully, and verify
100% residency with mincore. Shared sources and the executable are primed
without eviction. The main receipt records 0 resident cache pages after
private eviction and 115,805 resident pages after priming all inputs/artifacts
(474,235,026 bytes). Untouched mincore aliases are never dereferenced, so need
no SIGBUS recovery. Preliminary, differently primed cohorts are not used for
final A/B effects. Do not compare their file RSS with the final cohort.

Wall savings below are medians of paired differences; CPU-time savings are
means of paired differences. Bracketed intervals are paired bootstrap 95%
intervals, without correction for multiple comparisons. Kernel cycles are
samples/PMU counts, not wall-time conversions. Major faults were zero in the
main warm cohort. `/proc/PID/status` is sampled about every 0.15 ms for peak
RssAnon and RssFile; observed gaps reach about 3.2 ms. These are sampled peaks,
not allocation totals. Separate peaks need not occur simultaneously. File
RSS counts resident mappings, can include duplicate aliases, and includes
reclaimable pages already in the page cache; it is not extra physical RAM.

Profiles and raw logs stay in `target/startup-faults-round2/`. Small receipts
and reproducible drivers are in [startup-faults-round2](startup-faults-round2/).
The A/B off arm retains the common SIGBUS hardening of the existing data
validation alias; it disables all three optimizations. The original base
measurement is recorded separately, rather than treating unpaired visits as
an optimization delta.

## Attribution before changing the path

The original release binary at a7789ecf, ordinary warm-up, 31 visits:

| Program | Wall median ms | System mean ms | Minor faults | Kernel cycles M | Peak Anon KiB | Peak File KiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| empty tiered | 5.483 | 3.122 | 1211 | 13.62 | 3724 | 24084 |
| tiered page | 21.297 | 9.361 | 4848 | 45.70 | 17676 | 32912 |
| native page | 24.591 | 10.158 | 5657 | 49.77 | 20308 | 39308 |

Software fault events are collected at period one with addresses, MMAP2
records and 1 KiB user stacks; a sparse period-257 pass supplies 16 KiB stacks.
Read destinations/file descriptors from strace and GC/linear-memory ranges
join faults to mappings. Runs with lost records or throttling are excluded:
9/7/9 complete detailed baseline visits remain. Event counts are distinct
from unique virtual pages and from resident pages installed by fault-around.
Shared malloc arenas prevent assigning every page to a particular Vec; those
pages retain a phase/host-table label instead of a fictitious precise owner.

<!-- startup:faults:start -->
| Mapping/cause | Empty events | Tiered events | Native events | Ownership / opportunity |
| --- | --- | --- | --- | --- |
| ELF / libraries | 507 | 537 | 510 | process; loader/relocations |
| Source read | 0 | 652 | 652 | exact-byte identity + reflected source |
| Link-header read | 0 | 386 | 0 | avoidable anonymous input buffer |
| Unit Wasm read | 0 | 73 | 0 | owned unit representation |
| Deferred-body read | 0 | 17 | 0 | retained body record; currently owned |
| Nursery | 122 | 974 | 967 | allocated guest objects |
| Card table | 1 | 2 | 0 | already demand-backed |
| Old space / mark vectors | 0 | 0 | 0 | no collections/promotion |
| Placed script data | 0 | 290 | 0 | file reads + COW mutations |
| Other linear memory | 15 | 441 | 1768 | native data/sites + regexp auxiliaries |
| Runtime data-image alias | 20 | 22 | 22 | bootstrap/global-slot reads/writes |
| Native executable mappings | 31 | 69 | 270 | demand read/execute; includes literal pools |
| Native metadata/rodata mappings | 12 | 20 | 50 | module/type/constant metadata |
| Wasmtime runtime metadata | 276 | 163 | 247 | whole-Module owned registration/decoding |
| Script restore / Wasmtime tables | 8 | 708 | 473 | includes name/descriptor copies |
| Instance / GC auxiliary tables | 97 | 99 | 480 | per Store; includes crossing map |
| Link/bootstrap host tables | 1 | 240 | 70 | per Store |
| Other host/anonymous | 43 | 67 | 34 | owner unresolved within shared arenas |
| Allocator metadata | 47 | 47 | 79 | jemalloc/pthread allocation first touches |
| Thread stacks | 7 | 7 | 7 | guest + allocator background thread |
| Validation alias | 0 | 7 | 0 | temporary file-data validation |
<!-- startup:faults:end -->

Fault deltas at the phase marks (three instrumented visits; ELF loading
precedes the first mark). The engine column includes the CLI source read;
"program native" includes identity/cache lookup and script restoration.
Diagnostic proc reads are excluded by resetting resource counters after each
mark. Only phases through top-level execution are used; the later diagnostic
export enumeration materializes function references and is not program work.

<!-- startup:phases:start -->
| Phase | Empty faults | Tiered faults | Native faults |
| --- | --- | --- | --- |
| guest entered | 17 | 17 | 17 |
| engine | 34 | 709 | 713 |
| program native | 62 | 1247 | 520 |
| runtime native | 291 | 176 | 268 |
| instantiate | 123 | 126 | 536 |
| top level | 187 | 2070 | 3101 |
<!-- startup:phases:end -->

### Kernel partition

A joint pass pairs kernel fault-handler samples with the thread's most recent
software fault address. The final pass logs only memory ranges at the end,
avoiding proc/smaps inspection in the kernel budget. Each recording has a
fixed cycle period, varied across recordings from 2 to 4 million cycles to
reduce phase aliasing. User/kernel PMU counters are collected separately.
Counts by cause are estimates: short categories can have no samples and
neighboring handler/accounting costs cannot be split exactly. Raw and
normalized partitions are both retained in the JSON; normalization only makes
the sampled partition sum to the independent PMU budget. It does not remove
sampling uncertainty.

<!-- startup:kernel:start -->
| Kernel cause | Empty M cycles | Tiered M cycles | Native M cycles | What removes it |
| --- | --- | --- | --- | --- |
| ELF/library faults | 5.1 | 6.5 | 5.6 | process reuse / smaller loader image |
| Source read-buffer faults | 0.0 | 4.7 | 4.5 | reuse host-owned immutable source |
| Header read-buffer faults | 0.0 | 2.3 | 0.0 | mapped header (built) |
| Unit/body read-buffer faults | 0.0 | 1.3 | 0.0 | borrowed representation with stable ownership |
| Nursery/card faults | 1.3 | 6.6 | 6.4 | real object allocation; no blanket populate |
| Linear/COW/auxiliary faults | 0.3 | 5.3 | 10.6 | fresh-zero clipping; native data-image ABI next |
| Native executable mapping faults | 0.7 | 0.3 | 3.6 | touch less / retain Module |
| Native metadata/rodata faults | 0.3 | 1.1 | 1.5 | retain Module; read-in-place metadata architecture |
| Owned host/Wasmtime tables | 2.4 | 6.9 | 8.5 | avoid copies; remaining ownership shared by phase |
| Allocator/stack faults | 0.5 | 0.5 | 0.5 | threads already bounded; reuse process |
| mmap | 0.5 | 0.1 | 0.5 | retain mappings; virtual size alone is not touching |
| mprotect | 0.4 | 1.2 | 0.7 | reuse code/images across Stores |
| madvise | 0.1 | 0.1 | 0.0 | avoid unnecessary touches/purge work |
| explicit munmap | 0.4 | 0.3 | 0.4 | avoid temporary allocations; now small |
| file reads outside faults | 0.1 | 2.2 | 1.1 | mapped borrowed records |
| file lookup/stat/directory | 0.9 | 1.7 | 1.9 | bounded private-cache lookups/required validation |
| thread creation | 0.4 | 0.6 | 1.1 | guest/background threads; no warm Rayon/tier-up pool |
| scheduler/futex/timer | 0.1 | 0.1 | 0.1 | process/thread reuse |
| writes/other/skid | 2.3 | 5.5 | 5.5 | includes incomplete symbol/return attribution |
| Independent PMU budget | 15.6 | 47.5 | 52.4 | final address-space tail not inferred |

Profile receipts: empty tiered 27 complete runs (primed quiet pass), tiered page 23 complete runs (primed quiet pass), native page 24 complete runs (primed quiet pass). Each cell is a sampled partition, not a measured independent duration.
<!-- startup:kernel:end -->

Syscall counts/timing are from seven `strace -c -f` visits per case/arm.
Fault handling from user instructions is not a syscall and must not be added
as though strace's read/mmap totals explained all system CPU. Futex elapsed
latency is especially affected by the tracer. `perf trace --no-syscalls -F all
-s` works and confirms the guest thread owns most faults; raw syscall
tracepoints remain unavailable. `strace -k` itself crashed while unwinding;
ordinary strace completed, and perf stacks/source supply caller attribution.

<!-- startup:syscalls:start -->
| Syscall | Empty off → on: calls/ms | Tiered off → on: calls/ms | Native off → on: calls/ms |
| --- | --- | --- | --- |
| read | 25/0.111 → 25/0.116 | 30/1.543 → 30/1.437 | 25/1.324 → 25/1.345 |
| pread64 | 4/0.012 → 4/0.009 | 4/0.646 → 3/0.005 | 2/0.004 → 2/0.000 |
| mmap | 41/0.084 → 41/0.110 | 48/0.190 → 49/0.116 | 46/0.171 → 47/0.081 |
| mprotect | 19/0.086 → 19/0.099 | 38/0.142 → 38/0.124 | 33/0.137 → 33/0.112 |
| madvise | 4/0.020 → 4/0.020 | 4/0.019 → 5/0.039 | 4/0.016 → 4/0.018 |
| munmap | 6/0.028 → 6/0.030 | 6/0.039 → 7/0.037 | 5/0.020 → 5/0.022 |
| clone3 | 2/0.077 → 2/0.071 | 2/0.059 → 2/0.061 | 2/0.044 → 2/0.063 |
| openat | 29/0.132 → 29/0.146 | 57/0.215 → 57/0.169 | 49/0.159 → 49/0.133 |
| fstat | 13/0.027 → 13/0.022 | 41/0.068 → 41/0.054 | 33/0.039 → 33/0.039 |
| getdents64 | 0/0.000 → 0/0.000 | 42/0.095 → 42/0.091 | 42/0.057 → 42/0.069 |

Medians of seven independently traced executions; call timings are tracer-affected estimates, not untraced system CPU.
<!-- startup:syscalls:end -->

Mapping callers are the ELF loader, jemalloc extent allocation, glibc's
pthread arena/stack setup, Wasmtime's code/memory-image reservation and
publication, and placed-data mapping. mprotect publishes code and makes
linear/GC/guard ranges accessible; it does not imply all pages are touched.
The native code image is file-backed: phase smaps show **zero anonymous pages
in the native unit image**, while the runtime data-image aliases have 52 KiB
COW on empty and 60 KiB on the page. Code publishing is not copying the entire
code image into anonymous memory. Module retention already reuses code-image
mappings across Stores; each Store still needs its linear/GC mappings.

The previous 3–4 M unmapping-cycle premise predates default CLI fast exit.
Explicit munmap is a much smaller slice here. No new VMA pool was added.
A separate 41-visit, 2 kHz kernel CPU-clock probe reaches
`perf_event_exit_task_context -> perf_event_exit_task -> do_exit ->
exit_group`, but does not provide useful final `exit_mmap` coverage. Samples
of `vms_gather_munmap_vmas` under mmap/munmap are ordinary unmapping, not final
exit. **Final address-space teardown remains unresolved**, not zero; sampled
thread exit is only about 0.024 ms/visit and is an incomplete tail. No wall
saving is inferred from missing exit samples.

### Which touched pages are subsequently needed?

Faults do not count subsequent reads. Phase snapshots with clear_refs provide
read/write-again **upper bounds**, not a page access log: Referenced includes
writes, fault-around and shared-page activity. The saved phase-residency JSON
keeps those observations separate from exact fault counts.

* Source input: 2,668,373 bytes, 652 first-touch pages. The default SHA-256
  rereads all bytes; reflection retains the same owned source. There is no
  second warm snapshot source copy. Later reflection use is program-dependent.
* Link header: about 1.58 MB, 386 read-buffer faults on this record family.
  All encoded bytes are parsed/copied or names hashed before execution.
  The anonymous input buffer has no use after restore; its copied products do.
  Mapping removes that destination and its allocator-retained pages.
* Unit Wasm: 293,783 bytes plus small auxiliary records, 73 read faults.
  Consumers still own Vec bytes; tier0 metadata is validated/decoded from it.
  Deferred bodies: 64,757 bytes, 17 faults, retained and decoded on calls.
* Descriptors: 931,696 stable owned encoded bytes on the final page record.
  They are validated on restore; cold function access remains lazy. Retaining
  a mapping safely through body compilation/cache publication needs poison
  propagation beyond the linking boundary, so it was not substituted here.
* Names: 19,133 entries, 515,550 payload bytes. The old minimum owned layout is
  1,127,806 bytes before malloc size-class overhead. The new index is 229,596
  anonymous bytes and its retained file span 598,016 bytes. Names are read
  again during linking, including for a second Store; the index does not
  rebuild per Store.
* Nursery: empty allocates/touches about 0.47/0.48 MiB; tiered page about
  3.80/3.80 MiB, native about 3.78/3.78 MiB. No collection/promotion occurs.
  Old space and mark vectors add no startup first touches. The 8 MiB virtual
  card reservation touches only 0–2 pages. The crossing Vec<u16> eagerly
  zeros about 65,538 bytes (17 pages) despite no old objects; deferring it
  until promotion is a small unmeasured bound, not a nursery-sizing win.
* Native property sites occupy [2,328,496, 5,972,496), 891 intersecting pages.
  The old fill touches 890 new pages plus the boundary page already containing
  data. With the fill removed, 87 site pages fault (162 events because some
  read the shared zero page before writing), plus that boundary page: **803
  pages were touched solely by eager zeroing**. This is exact for these runs,
  not an inference from RSS. Other programs may use more site pages.
* Placed tiered data: phase smaps show 3,312 KiB resident, of which 952 KiB
  (238 pages) are COW anonymous and 2,360 KiB remain file-backed. Faulting
  callers include `fs_tier0_feedback_window`, `fs_read_own_entry_at` and
  memcpy/deferred-bytecode placement. The trace does not give a reliable
  per-symbol division of those 238 COW pages. The runtime image has 60 KiB COW.
* Native unit data still copies about 1.68 MB with memory.init (the detailed native
  profile has about 480 linear memcpy faults, including auxiliary memories). Mapping it would require
  alignment/layout and entry-ABI work to suppress the subsequent copy,
  plus guarded mapping. That is a remaining architectural candidate, not
  a measured saving in this round.
* Immutable native/module pages have Module lifetime and are reclaimable.
  clear_refs shows only a subset referenced in each later phase, but cannot
  establish exact reread counts per original metadata page. Original read
  encodings can be dead while their owned Wasmtime tables remain live.

An empty/smaller nursery would not avoid the pages holding actual objects.
The allocation includes required bootstrap/declaration objects, some of which
could only be avoided with a separate correct lazy-declaration design. Blanket
heap populate is not used (the preceding study made empty 1.1 ms slower).

## Implemented changes

### Switches, ownership and failure handling

* `FERROSCRIPT_SKIP_FRESH_ZERO=0` restores the old initializer; default `1`
  skips only the intersection outside the pre-grow memory size. Existing bytes
  are still cleared, including when a retained Store reuses memory. The check
  keeps page counts until the partial-page boundary, including the 4 GiB case.
  Separate unit cache tokens prevent either A/B arm using the other's code.
* `FERROSCRIPT_MAP_LINK_HEADER=0` restores an owned read buffer; default `1`
  maps headers at least 64 KiB. Small records keep the cheaper read path. The
  temporary placed-data validation alias now uses the same guard. Unsupported
  platforms, exhausted guard slots and mmap failures fall back to exact reads.
  The record format and all collision-resistant source/configuration checks
  are unchanged.
* `FERROSCRIPT_MAP_LINK_NAMES=0` restores each name's owned allocation; default
  `1` retains raw UTF-16 bytes with a 12-byte offset/length index for eligible
  independent file-restored units. Public in-memory restore and mutable
  `ScriptUnit` names retain their old representation. Eligibility bounds both
  resident page span plus index against the former minimum owned byte cost,
  and retained virtual span to at most four times that cost (minimum 64 KiB).
  Decoder-only pages are discarded with DONTNEED after restore; the view is
  reused when the same transport links another Store. It is dropped when the
  transport is dropped; there is no global mapping cache.
* `FERROSCRIPT_POPULATE_LINK_HEADER=1` is an opt-in experiment. It requests
  MADV_POPULATE_READ only for the header that will be fully parsed. Unsupported
  advice falls back to demand faults. It does not populate the heap, code,
  unused functions or script data.

Every new byte mapping uses the existing placed-data SIGBUS registry. A fault
past a truncated file is repaired with an anonymous zero page and poisons the
mapping. Registry entries are removed before munmap. A retained byte mapping owns
a cloned file descriptor, so atomic path replacement keeps the original inode valid.
An fstat length check also catches truncation within the last page, which need
not signal. Header and data views are checked after decoding; retained names
are checked before and after linking, before guest execution or deferred-body
compilation. The shared registry has 256 slots; exhaustion uses owned fallback.
Cache files remain immutable, privately owned, atomically published records;
this does not authorize concurrent in-place mutation.

Only byte slices borrow a guarded mapping. Runtime identity is copied before
String::from_utf8, and the general descriptor fallback first copies bytes into
stable storage. Even a repaired page must never invalidate a live `&str`.
Descriptors deliberately keep their stable owned encoded copy: later body
compilation and cache publication must not consume a repaired mapping before
observing poison. The source remains an owned shared string for reflection;
unit Wasm, dependencies, sites, the name index and decoded descriptor fallback
remain owned. Wasmtime's deserialized Module/type metadata remains owned and
is already shared across Stores by real embedders.

A second Store gains the per-Store initializer change; header decoding and name
preparation are once per restored transport, not repeated per Store. Retaining
a header/name view through several links shares that immutable work. No
long-lived embedder is asked to retain a CLI-only leak: the library's normal
Store/module/engine destruction remains enabled.

## Paired results before the final main merge

Positive savings mean the later arm did less work. The arms are cumulative:
old (all off), fresh (zero-fill clipping), mapped (+header view), all (+name
view), populate (+opt-in bulk advice). Each arm is independently warmed.
Small negative controls and confidence intervals are reported rather than
rounded into gains. System-time intervals are wider and are preserved in the
JSON; do not rank small effects from the user/system split alone. All-off includes the shared validation-alias safety fix.

<!-- startup:results:start -->
| Program | Wall median ms | System mean ms | Minor faults | Peak Anon KiB | Peak File KiB |
| --- | --- | --- | --- | --- | --- |
| empty tiered | 5.45 → 5.50 | 3.08 → 2.93 | 1246 → 1246 | 3760 → 3760 | 16948 → 17088 |
| tiered page | 21.01 → 19.88 | 9.83 → 8.65 | 4847 → 4253 | 17688 → 15212 | 27448 → 27496 |
| native page | 24.35 → 22.97 | 11.19 → 10.06 | 5639 → 4902 | 20320 → 17100 | 37692 → 39136 |

Cumulative individual changes (positive savings; File is also a saving, so a negative value means higher file RSS):

| Program | Change | Wall saved ms [95%] | System saved ms | Faults saved | Anon saved KiB | File saved KiB |
| --- | --- | --- | --- | --- | --- | --- |
| empty tiered | fresh-zero clipping | -0.01 [-0.11, 0.12] | 0.32 | 0 | 16 | 164 |
| empty tiered | mapped header | -0.08 [-0.15, 0.09] | -0.07 | 0 | 4 | -72 |
| empty tiered | mapped names | 0.01 [-0.10, 0.10] | -0.10 | 1 | -16 | -180 |
| empty tiered | bulk header prefault | -0.02 [-0.16, 0.11] | -0.23 | -1 | 8 | 172 |
| tiered page | fresh-zero clipping | -0.17 [-0.33, -0.07] | 0.14 | -5 | 4 | -16 |
| tiered page | mapped header | 0.64 [0.46, 0.76] | 0.78 | 366 | 1536 | -32 |
| tiered page | mapped names | 0.61 [0.50, 0.74] | 0.25 | 233 | 936 | 16 |
| tiered page | bulk header prefault | 0.05 [-0.11, 0.26] | -0.19 | 1 | 4 | 28 |
| native page | fresh-zero clipping | 1.33 [1.15, 1.51] | 1.67 | 737 | 3220 | -1456 |
| native page | mapped header | -0.01 [-0.17, 0.09] | -0.56 | 1 | -16 | 24 |
| native page | mapped names | -0.05 [-0.18, 0.23] | 0.02 | 0 | 20 | -4 |
| native page | bulk header prefault | 0.00 [-0.15, 0.21] | 0.31 | -2 | 0 | 32 |

Task fault accounting is used above. Bulk advice can reduce perf software fault events without eliminating kernel-internal prefault work: the tiered all/populate arms have 4253/4252 task faults, while perf counts 4248.0/4228.0. Its kernel instructions increase; no reliable wall gain supports enabling it.

The main accepted wall blocks had 1-minute load 9.62–14.51; host busy 10.98–21.93%. 2 busy blocks were rejected. A high load average can persist after CPU activity subsides; acceptance uses sampled CPU busy.

Fresh-zero tiered negative-control replication in a separate primed cache, 31 visits: 0.03 [-0.61, 1.21] ms saved. The shared cached tiered entry does not use native unit site initialization; file-family/layout and run variability must not be treated as native-zero work.
<!-- startup:results:end -->

The source, encoded descriptor copy, unit Wasm, dependency/site vectors,
compact name index and Wasmtime Module/type tables remain owned. No weak hash
or reduced validation is used. Header/name record bytes and version are
unchanged; old wire records still use the existing parser/fallback. The
fresh/full-zero suffix binds the code-generation difference in unit keys,
including bootstrap/body-cache families, so A/B arms cannot reuse each
other's generated code.

## Confirmation after the final main merge

The tables above and the kernel attribution describe the a7789ecf-based tree
before the unrelated console/fetch landing. The release CLI rebuilt at
`8a942323` includes those changes and the owned-fallback fix. These are nine
visits per arm, with freshly primed private records and the same quiet rules.
System-time splits are noisy on these short processes; all intervals and
counter evidence are retained in the JSON. Do not use the larger original
cohort to claim the exact absolute cost of the final runtime image.

<!-- startup:merged:start -->
| Final-merge CLI | Wall ms off → on | Paired saving [95%] | System mean ms off → on | Faults off → on | Anon KiB off → on | File KiB off → on |
| --- | --- | --- | --- | --- | --- | --- |
| empty tiered | 5.66 → 5.67 | 0.04 [-0.73, 0.66] | 1.95 → 3.06 | 1258 → 1256 | 3756 → 3744 | 16652 → 16164 |
| tiered page | 21.77 → 20.88 | 0.85 [0.74, 1.35] | 11.13 → 10.43 | 4930 → 4335 | 17696 → 15224 | 26164 → 26012 |
| native page | 25.40 → 23.95 | 1.28 [1.06, 1.53] | 12.09 → 10.58 | 5716 → 4996 | 20288 → 17116 | 35652 → 35764 |

On the final merge, mapped headers save 0.55 [0.15, 1.27] ms and mapped names 0.66 [0.31, 0.89] ms on tiered page. Native fresh-zero clipping saves 1.35 [0.92, 1.72] ms. The tiered fresh-zero control shifts by -0.27 [-0.69, -0.18] ms; the source work/counter changes are tiny and the separate 31-visit control did not reproduce a consistent effect. This control shift is retained, not credited as a saving.

The final native producer range is data [649,640, 2,327,768), sites [2,327,768, 5,971,768). The exact 803-unused-page counterfactual above belongs to the earlier layout; no new exact page-reuse count is asserted for the changed boundary. The final record has 19,134 names and 931,696 descriptor bytes.

Final-merge confirmation with **two live Stores and retained Modules**, full teardown, nine visits per arm (whole-process totals, not per-Store latency):

| Program | Wall off → on ms | Faults off → on | Anon KiB off → on | File KiB off → on |
| --- | --- | --- | --- | --- |
| empty tiered | 6.87 → 6.85 | 1515 → 1514 | 4644 → 4672 | 17556 → 17608 |
| tiered page | 32.56 → 31.56 | 6854 → 6390 | 25008 → 23076 | 29096 → 29020 |
| native page | 37.52 → 34.50 | 8892 → 7460 | 32876 → 26452 | 36644 → 36708 |
<!-- startup:merged:end -->

## Retained Modules and later Stores

The diagnostic creates N Stores with one Engine, runtime, shell, script Module
and restored transport. Earlier Stores stay alive: N2−N1 is an incremental
concurrent-Store estimate, including eventual normal destruction, not a
sequential navigation latency. `FERROSCRIPT_RUN_FAST_EXIT=0` forces full
release in both arms. The separate large file-restore regression executes two
**sequentially dropped** Stores with retained Modules and real tier-up.

<!-- startup:stores:start -->
| Program | N2−N1 wall ms off → on | Incremental wall saved [95%] | Incremental faults off → on | Incremental Anon saved KiB | Incremental File saved KiB |
| --- | --- | --- | --- | --- | --- |
| empty tiered | 1.16 → 0.98 | 0.45 [0.13, 0.59] | 256 → 256 | 24 | 80 |
| tiered page | 10.61 → 10.78 | 0.04 [-0.39, 0.30] | 1907 → 2038 | -540 | 64 |
| native page | 11.69 → 10.21 | 1.54 [1.20, 1.79] | 3173 → 2451 | 3208 | 16 |

These differences of separate whole-process runs have startup-subtraction noise: the empty control itself shifts. The tiered second-Store user-instruction increase is only about 0.025% (two guard checks and compact iteration), and native work drops by about 0.10 M instructions. Cumulative two-Store tiered faults and anonymous RSS both fall; the direct phase measurement below avoids startup subtraction.

| Direct page-2 phase | Wall off → on ms | Wall saved [95%] | System saved ms [95%] | Faults off → on |
| --- | --- | --- | --- | --- |
| empty tiered | 1.06 → 1.04 | 0.01 [-0.00, 0.04] | 0.07 [-0.19, 0.33] | 250 → 249 |
| tiered page | 10.73 → 10.85 | -0.10 [-0.19, -0.01] | 0.24 [-0.39, 0.88] | 1842 → 1995 |
| native page | 11.59 → 10.47 | 1.10 [1.03, 1.25] | 0.60 [0.02, 1.23] | 3171 → 2443 |

31 visits per arm, LOAD_CPU phase marks only; no smaps/export enumeration in these timings. RSS is reported from the separate ordinary uninstrumented cohort above.
<!-- startup:stores:end -->

The header change can move first touches into a later Store: in the old path,
freed anonymous read-buffer pages can satisfy later host-table allocations.
That is allocator reuse of previously faulted pages, not a second descriptor
restore in the mapped path. Report both incremental and cumulative costs;
there is no claim that every later Store receives the first-load saving.
File RSS can count the same clean backing page in several Store mappings.

<!-- startup:many:start -->
Supplemental **untimed**, pinned allocation probe, seven visits per arm with the host busy; no wall/cycle claim is made from this probe. All Stores stay alive.

| Tiered page Stores | Cumulative faults off → on | Peak Anon KiB off → on | Peak File KiB off → on |
| --- | --- | --- | --- |
| 1 | 4929 → 4337 | 17692 → 15216 | 25992 → 25896 |
| 2 | 6835 → 6373 | 24960 → 23024 | 28652 → 28748 |
| 3 | 8853 → 8366 | 32592 → 30656 | 31464 → 31392 |
| 4 | 10667 → 10236 | 39596 → 37792 | 34144 → 34180 |

The 131-fault second-Store difference is not repeated at each later Store: cumulative savings remain roughly 430–590 faults through four Stores. This supports allocator reuse/deferral rather than an extra repeated descriptor representation.
<!-- startup:many:end -->

CLI benefits include transport preparation and native fresh pages. Browsers
and workers that already retain Modules amortize transport/Module work;
native fresh-region clipping repeats per Store when growth is needed. If a
snapshot already supplies accessible site memory, the code still clears it
and does not claim a fresh-page saving. No Store-release or trim entry point
is weakened; library destruction remains complete.

## Steady-state guard and ranking

<!-- startup:steady:start -->
| Native long workload | Wall ms off → on | Wall saved [95%] | User instructions M off → on |
| --- | --- | --- | --- |
| objects-native | 4271.59 → 4252.55 | 0.21 [-87.24, 192.51] | 91732.81 → 91732.81 |
| acorn-native | 5250.91 → 5075.44 | 93.96 [-106.18, 231.75] | 76619.01 → 76619.01 |

App-objects runs 300 iterations, Acorn 40. Output digests match in both arms. No hot operation changed; only unit initialization differs. This is a small steady-state guard, not a replacement for the integrator’s performance gate.
<!-- startup:steady:end -->

<!-- startup:ranking:start -->
| Built candidate | Benefiting case | Wall saved ms [95%] | Faults saved | Anon saved KiB |
| --- | --- | --- | --- | --- |
| native fresh-site zeroing | page-native | 1.33 [1.15, 1.51] | 737 | 3220 |
| mapped link header | page-tiered | 0.64 [0.46, 0.76] | 366 | 1536 |
| mapped name views | page-tiered | 0.61 [0.50, 0.74] | 233 | 936 |

For default tiered pages, keep header and name views enabled. For native units, keep fresh-region clipping enabled. Empty has no supported gain. Keep bulk prefaulting off. Name/descriptor lifetime and failure handling are more important than eliminating the final stable copy. The fresh-zero tiered control is reported with its replication rather than assumed to be exactly zero.
<!-- startup:ranking:end -->

The next larger native opportunity is imported-memory data placement rather
than another heap capacity knob; its copy faults are observed but its saving
is only a bound until an aligned guarded data-image ABI is built. For the
tiered path, source ownership, descriptor ownership and live guest objects
now dominate the remaining avoidable-copy discussion. Wasmtime's owned type
registry/deserialization work is still once per Module and is already
amortized by the real embedders. No registry snapshot or lazy type-group
registration was added.

## Validation and limits

<!-- startup:checks:start -->
| Final foreground check | Result |
| --- | --- |
| js_regressions | js regressions: 802 passed; 0 failed |
| lib | test result: ok. 549 passed; 0 failed; 26 ignored; 0 measured; 0 filtered out; finished in 156.83s |
| cli | test result: ok. 24 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 23.44s |
| corpus threshold 2 + CHECK_ENCODE | test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 574 filtered out; finished in 594.10s |
| corpus threshold inf + CHECK_ENCODE | test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 574 filtered out; finished in 93.60s |
| agents.py check | passed (exit 0) |

Final complete pass is on merged head 8a942323. Each command ran once in that pass with timeout, a log and the agent wrapper’s memory-capped scope (8 GiB test / 4 GiB build defaults). Earlier passes also passed. Raw logs/status are under target/startup-faults-round2/checks-complete. Focused replacement/truncation/zero/invalid-record, registry exhaustion/reuse, fresh-zero and two-Store tests passed; encoded-descriptor-off and header-off/general fallbacks passed. No Test262 runner was invoked.
The host-page-bound refinement was followed by the two-Store regression and full lib/CLI reruns: 549 library tests and 24 CLI tests passed. The complete corpus pass used the equivalent 4 KiB bound on this host.
<!-- startup:checks:end -->

New mapping tests cover atomic replacement (old inode stays valid), truncation
past a page, truncation inside a page, zero length, a nonzero file offset,
invalid decoding, prefault failure and exhaustion/reuse of all registry slots
(in an isolated child process). The large cached-unit test covers
mapped names, encoded and general descriptor restoration, Unicode/captures,
reassigned globals, toString, stack positions, reflection and two sequential
Stores with real tier-up; late name-file truncation rejects linking. Fresh
zero tests cover new/reused/partially overlapping memory and the 4 GiB page
count boundary, plus a real producer entry. The JS regression stdout comes
from Node. No Test262 suite was run.

Limits: individual COW causes and original-page rereads remain bounds; final
process address-space teardown is not sized. The unit-Wasm/body records and
stable descriptors still copy. No collector policy, VMA pool, native data-image
ABI or read-in-place Wasmtime metadata format was built. A full kernel/phase
profile was not repeated after the final console/fetch merge; its nine-visit
confirmation and checks are separate. Unsupported-platform safety fallbacks
may read the validation data instead of mapping it; that path is not timed on
this Linux host. Large-table name
views have bounded retention, an owned fallback and explicit failure checks.
All source changes are committed separately; origin/main is merged without
bringing either earlier startup branch into this tree. No push was made.


---

Raw evidence files over 30 KiB that this note links to are not on `main`. They are on branch `agent/startup-faults` at commit `afdcaca9`.
