# Preparation pages reused without duplicate source

Branch `agent/mem-retained`, merged `30302a5f`. Commits `225c48e4` (startup
reserve), `23d9792f` (catalog lifetime), and the following source-sharing commit.
Evidence: `target/mem-retained/session13/` (uncommitted). No unit/runtime or
snapshot wire-format change; no lazy cache identity bump is needed.

## Cost and changes

Session 12 purged every jemalloc arena after large preparation. Startup then
faulted freed pages back in. The CLI now routes buffers above 512 KiB rather
than 4 MiB to the oversize arena. At preparation completion it purges other
arenas and keeps the compiler thread's ordinary dirty pages for startup reuse.
The reserve is capped at 64 MiB, measured with basic jemalloc counters (no
optional stats feature). Failed accounting or an oversized reserve falls back
to full purge. The existing post-native-view callback still purges every arena.
The CLI's one-second background decay and scratch's independent 64 MiB cap,
two-second expiry and explicit release remain. Scratch is released before the
allocator reserve is kept. Live allocations are never purged.

`run_lazy_program_with_reclaimers` accepts separate startup/native-view
callbacks. The existing single-callback API passes its callback to both and
preserves its behavior. Other embedders retain their allocator policy.

Direct emission moves only functions, captures, classes, private names and
names into `PlacementCatalog`, plus one dynamic/with summary. Binding and scope
tables and construction indexes die before setup allocates output. There is
no copied table or new cache. The separate type prevents later accidental
reads of retired binding tables; deferred plans already own their layouts.

Allocation traces found another full-source copy in `script_sources::insert`:
TypeScript's snapshot and source registry independently owned 8,927,529 bytes.
A snapshot now owns its request through Arc. During lazy compilation a scoped,
nestable pin lets registration share that immutable request's source. Only
sources >=64 KiB qualify, with zero-capacity name and parameter buffers.
Source slack must be <=min(length/8, 64 KiB); otherwise registration keeps the
owned-copy fallback. This prevents a small view from keeping a large backing
buffer or realm name maps alive. Registry accounting includes retained source
capacity, request/empty-name-vector storage and their Arc headers. Small text
keeps its compact owned representation. Snapshot request Arc ownership adds
one small allocation; the source registry also has a representation tag.

The compiler pin is restored on success, errors and unwinding. A successful
program owns the source for its existing lifetime; a failed compilation keeps
no new root. Private snapshot mutation uses Arc::make_mut, preserving an
already prepared program's text. Arc serialization is transparent: decoded
snapshots and cache identities retain the previous encoding.

132 placement hints were refreshed from print/dom fault and instruction
samples, including renamed/introduced source and placement helpers. Loader
relocation bounds are preserved. The preparation example does not use these
CLI-only hints or relocation-page discard.

## Page and small-script measurements

Release CLI, CPU 10, one compiler/Rayon thread, fixed runtime/engines cached,
script units cold. Same concatenated dom/base/check fixture as e2e.py; exact
output checked each run. Seven alternating pairs, direct-child wait4 medians:

| Workload | Session 12 peak -> final peak KiB | Minor faults before -> final |
| --- | ---: | ---: |
| print(0) | 18,604 -> 18,224 | 1,571 -> 1,556 |
| dom-shim.js | 19,792 -> 19,200 | 1,650 -> 1,634 |
| page | 93,884 -> 90,028 | 25,645 -> 24,105 |

Page peak -4.11%, faults -6.01%. Final peak is below cb0b9963's recorded
93,108 KiB, and faults below the pre-purge 24,776. Earlier seven-pair reserve
alone: peak 92,724 -> 90,968, faults 25,421 -> 24,291. Retiring catalog tables
then recovered about 180 more page faults. Small fixed-cost increases during
those intermediate changes were recovered by the final placement refresh.

Final page instructions 1,247,277,789 -> 1,246,987,008 (-0.023%); cycles
944,847,465 -> 932,479,428. No precise cycle improvement is claimed on the
shared host. Final ELF 88,890,224 bytes versus 88,917,944 (-0.031%).
A separate three-pair destructor/smaps diagnostic gives post-run RSS
48,792 -> 49,576 KiB, anonymous 17,784 -> 17,832 KiB: the small increase is
mostly file residency. Session 12's large post-run anonymous reduction remains.

## TypeScript bisect and final measurements

The CLI placement hints/relocation discard cannot explain tier0_prepare.
Reverting compact Wasmtime indexes did not fix its regression. Reverting only
mapped manifest loading did. A diagnostic fixed 1 MiB glibc mmap threshold
also removed it; allocation traces showed equivalent preparation requests.
The mapped loader avoided a large temporary allocation, changing subsequent
glibc reuse. No allocator priming or glibc policy change is shipped.

Five quiet alternating pairs, matched-length binary paths, source-cold release
probe, whole-process wait4/perf. Before = merged main; final includes guards:

| Config | Peak RSS KiB before -> final | Minor faults before -> final |
| --- | ---: | ---: |
| CLI | 124,256 -> 124,084 | 36,403 -> 33,142 |
| Bowser | 118,828 -> 118,792 | 36,139 -> 32,872 |

Faults improve about 9%; peak is flat in this repeat. Instructions are
1,482,323,962 -> 1,480,775,882 (CLI), 1,468,610,558 -> 1,467,265,559 (Bowser).
Cycles change -1.35%/+0.83%. Earlier three-pair RSS results varied up to +4.9%
for Bowser; the quiet repeat did not reproduce that increase. Keep the RSS
check in integration rather than inferring it from lower allocation traffic.

Windowed Bowser total (three pairs): a71575b5 / merged main / final faults
26,380 / 28,074 / 24,770. Final recovers the whole regression and improves
on the earlier baseline by 6.10%; instructions 1,377,869,365 -> 1,376,697,539
versus merged main. Whole-process faults also beat a71575b5 (35,575 CLI /
34,952 Bowser in that comparison). The peak remains in preparation; reducing
post-emission copies does not establish a lower preparation peak.

## Validation, rejected experiments and next step

Three new ownership tests cover Unicode sharing after snapshot release,
copy-on-write mutation, excessive-capacity fallback, error cleanup and snapshot
roundtrip. The large later-script/finalization roundtrip, three source-registry
tests, and five direct-placement tests pass. New JS regression checks sibling
captures, shadowing, shared mutation and independent invocations; ordinary
whole-module and independently linked runs pass. Filtered independent corpus
(arrows/class context/new capture case) passes at inf, both optimization modes;
the capture case also passes with promotion at 2. Encode-checked linked/name
fixtures and >1 MiB Unicode/reflection fixture pass at thresholds 2 and inf.

Test262: built-ins/Function/prototype/toString and language/function-code,
441/441 variants at threshold 2, both default and optimized runner settings.
No runner, adapter, gates, agent scripts or campaign ledgers changed.
Whitespace and agents.py check pass.

Rejected: delaying full purge until after linking raised page peak to 103 MiB.
A capture-propagation dedup experiment saved ~0.2% faults for more instructions;
it is not retained. A first ownership test used excess-capacity text and
correctly selected fallback; its compact-sharing fixture was corrected.

Remaining costs: original input ownership, parsed/scoping data, cold descriptors,
fixed runtime/native compiler text and allocator reservations. Hosts that own
source should prefer the consuming independent constructor to avoid their own
borrowed-input copy. Further peak work belongs in preparation's live working
set; source sharing removes a later duplicate, not the earlier parse peak.
