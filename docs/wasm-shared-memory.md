# Shared WebAssembly memory

**Shared memory and the required checks pass; presence is inside the narrow budget. The final follow-up receipt below supersedes the historical blocker measurements.**

Work starts at main `c5519b19` on `agent/wasm-shared-memory`. The pinned WPT
snapshot is `daaca7cb`, kept under target/. Baseline: **1,262 passed / 55 failed**;
memory is **64 passed / 8 failed**, with no memory setup failures.

## Cost and ownership model

Ordinary ArrayBuffers must keep their existing element funnels. Ordinary shared
buffers must keep the cluster accessor, adding at most a cheap backing selector;
the foreign-memory dispatcher is installed only after a foreign backing is
actually exposed. Bulk copies must use the selected allocation, not a copy of
that allocation. Buffer wrappers own handles, and pending waits must own their
data block too: retaining an address alone permits reclamation and reuse while
an asynchronous waiter is pending.

The existing SAB allocator reserves a block in the cluster's memory and keeps
its length in a header. A Wasmtime shared memory is a separate allocation whose
base never moves and whose length is published atomically; it has no SAB header.
Its fixed buffer wrappers retain their own length, while growable wrappers read
the allocation's length. These two backings must share operation/copy signatures
and the existing host dispatch rather than add per-element Rust trampolines.

## Synchronization and budgets

One cluster FIFO will be keyed by backing identity and byte address, containing
both native and promise waiters. The expected-value check and enqueue are under
the same mutex used by notify. Callbacks and interruption checks must run outside
that mutex. A ten-millisecond timed park allows epoch/fuel checks even for an
infinite wait. Native blocking time is charged at one fuel unit per elapsed
microsecond when fuel is enabled; no fuel is charged when it is disabled.
Termination remains a host trap, never a catchable author Wasm exception.

The wait queue and per-store pending set are bounded at 4,096. Completion,
timeout, cancellation and teardown remove entries. Native waiters hold the
allocation throughout the call; async pending entries hold its owning handle.
No per-element ownership work belongs in typed-array or Atomics operations.

The Rust embedding host gains optional shared-state access with an on-demand,
non-blocking default. CLI/server agents retain their existing blocking policy;
window hosts remain non-blocking unless explicitly overridden. Stores executing
native Wasm also need the same CanBlock flag and interruption checks.

Allocation/growth must reserve cumulative bytes and memory counts, honor the
current Store limiter and roll back on refusal. Cross-agent aliases must not
double-charge views; per-store attachments are bounded and released at teardown.
Shared growth must never signal a dead or concurrently executing owner's Wasm
global through the existing non-shared growth pointer.

## Implementation checkpoints

At the first checkpoint the existing queue became interruptible and pending
waitAsync operations retained backing handles. Construction stayed rejected
until accessors, native queue integration and growth accounting were connected.
Measurements, exact API signatures and final coverage will be recorded below.

The connected spine passes its original JS regression and six native tests:
atomic arithmetic aliases the same bytes; native notify settles a JS promise;
fixed wrappers survive growth, including grow(0) replacement; GSABs track the
allocation; cross-backing copies and DataView/Float64Array access agree. The
native tests cover mixed FIFO order, lifetime, timeout/cancellation, fuel,
epoch, CanBlock, receiving-store reservations and rollback. The final validation receipt below supersedes this early checkpoint.

## Ownership and embedding contract

Main `7e17caf2` was merged cleanly after the integrator's pause. Its fresh
release reference retains 1,262/55 WPT assertions. Shared backing tables,
selector maps and pending queues are per Store/agent; allocation owners and
waiter lists are per agent cluster. The four funcref service/accessor globals
are agent-wide under `realms::classify`. SAB constructors, prototypes and
sentinel records remain per realm. The ownership test now checks these
choices, and the two-realm regression uses one backing and waits across realm
switches, including waitAsync settlement. Native and JS growth capture the
logical buffer's realm through the existing dirty flag. A shared grow touches
only the current Store's private signal, never the allocation owner's globals.

Rust API additions (existing signatures are unchanged):

* `Host::shared_memory_state(&mut self) -> &mut SharedMemoryState` has a default
  backed by lazily allocated embedding state; custom hosts need not implement it.
* `enable_shared_memory(&mut Store<T>, Instance) -> anyhow::Result<()>` enables
  ordinary SABs explicitly. Shared Wasm use installs these services on demand.
* `set_shared_memory_can_block(impl AsContextMut<Data=T>, bool)` sets both JS
  and native-Wasm policy. Generic hosts default to false; the CLI keeps true.
* `SharedBufferTransfer::from_buffer(context, runtime, buffer)` creates a
  Send+Sync message payload with no GC references; `to_buffer(context, runtime)`
  creates an owned, traced receiving-realm wrapper over the same bytes.
  `wasm_memory()` exposes its optional Wasmtime shared memory to trusted hosts.
* `SharedMemoryCluster::new`, `attach` and `close` establish membership and
  teardown. Close before joining workers; Store destruction withdraws its
  async entries. Cross-cluster attachment is refused.
* `SharedMemoryState::set_waker(Arc<dyn Fn()+Send+Sync>)`, `has_ready_waiters`
  and `next_wait_deadline` let a nonblocking window host post its own event-loop
  task and arm its own timer. The callback runs on the notifying agent, outside
  queue locks, once per empty-to-ready transition. It must enqueue work rather
  than enter a Store on the notifying thread; use a weak/bounded event-loop
  handle. No background thread is retained per wait.

An embedder implementing the raw host contract needs the new foreign-backing
protocol, not just the old cluster-header implementation: op 0 returns the
selector in its high word (the new runtime passes a=1), op 10 reads the wrapper
length, op 11 grows a page-aligned target length, and accessor code/direction
high bits select a backing. Old runtime wrappers are rejected before reading
an absent header. Rust hosts get this implementation automatically.

Limits: 128 author memories, 256 MiB per memory and 512 MiB cumulative committed
memory per Store; aliases/views are charged once per backing per receiving
Store. The current Store's ResourceLimiter applies to allocation/growth;
receiving Stores' fixed author quotas are reserved transactionally on growth.
Custom mutable limiter callbacks are only invoked on the initiating Store,
since another agent's Store cannot be entered concurrently. Logical Wasm
maxima remain unchanged. GSAB maxima above the signed ArrayBuffer length limit
fail with RangeError. Accessor slots are bounded at 258 (two initial slots plus
two per backing); each of the ordinary/foreign helper caches retains at most
four Engines (eight distinct Engines across both caches). Accessors are
compiled/instantiated only at first buffer exposure. Queue/pending caps are
4,096; completed entries release backing owners. User-held wrappers remain
GC-managed; Wasmtime definitions and bounded prototype/accessor metadata have
Store lifetime. Memory-object structured cloning is outside this slice; buffer
cloning/transport aliases the native allocation.

A final allocation-failure regression verifies that an uninstalled author
instance refunds its memory/table count reservation, while a data-initialization
failure after installation remains charged. The cumulative instance-attempt
count remains bounded, since failed registration can retain compiled-module
metadata. Tests also cover a limiter refusing native growth, logical maxima,
zero-growth replacement, and many zero-page memories reaching the count cap.


## Completed behavior and retained costs

| Requirement | Implementation |
| --- | --- |
| Shared constructor and author threads | Shared memory with a required logical maximum; definition/import/export and atomic instructions enabled under the existing policy hook |
| Shared buffers | No copy: fixed frozen SAB wrappers retain their old length; a successful grow, including zero, replaces the current fixed wrapper |
| Growable buffers | `toResizableBuffer()` returns a GSAB over the same allocation; live views read allocation length; `toFixedLengthBuffer()` snapshots it; SAB growth must be page aligned |
| Wait/notify | One backing-and-byte-address FIFO for JS wait/waitAsync/notify and native wait32/wait64/notify; comparison and enqueue share its mutex |
| Cancellation | Ten-millisecond budget polls, fuel charged for blocking time, native CanBlock checks, explicit cluster close before worker joins, and queue/root removal at teardown |
| Store limits | Current-store limiter admission and failure callbacks; transactional cumulative quotas for all attached stores; view aliases do not charge twice |
| Agent transfer | `SharedBufferTransfer` transports the buffer with fixed/growable semantics and allocation ownership; workers must use the same Wasmtime Engine and agent cluster |
| Realm ownership | Backing tables, indices and host queues are agent-owned; bytes and native wait lists are cluster-owned; constructors/prototypes stay realm-owned |

The shared accessor accepts the existing operation and bulk-copy signatures.
Only foreign backing exposure creates its dispatch table and router. Regular
backing access then takes the zero-selector path; per-element reads/writes never
enter Rust. Cross-backing copies use a Wasm byte loop, preserving raw floating
point bits without a temporary copy. Native-only modules need no accessor table.
The cluster's ordinary SAB allocator reserves a shared linear memory and commits
one initial 64 KiB page; foreign payloads stay in their own native allocations.

No existing embedding API signature changed. The optional Host method and public
transfer/cluster/policy methods above are additive. An embedder transfers a
buffer token, attaches the receiving agent to its cluster, and wraps that token
in the receiving realm. It must post waker callbacks onto its own event loop,
arm `next_wait_deadline()`, pump jobs when ready, and close the cluster before
joining blocked workers. This implementation creates no thread per wait. Raw
hosts implementing the contract themselves must implement the foreign-backing
selector protocol. Memory-object structured cloning and cross-process transport
remain outside this change; buffer transfer and same-agent structured cloning
are implemented.

Bounds are cumulative, including zero-page memories: 128 author memories and
256 author instance attempts per Store, 256 MiB per memory, 512 MiB committed
memory across its author memories, 256 receiving Store reservations per backing,
4,096 queued waiters per cluster and 4,096 pending operations per Store. User
allocation owners, prototype roots and accessor instances have Store lifetime;
they are bounded but do not disappear merely because JS drops its last Memory
wrapper. Completed pending operations release their backing owners and shrink
oversized queues. Teardown removes pending host records and guest promise/timer
roots; nonblocking hosts receive a wake outside queue locks. The host must avoid
a strong reference cycle in its waker callback.

A shared grow serializes allocation changes with a permit, consults the current
limiter outside the memory lock, reserves receiver quotas, and commits only after
native growth succeeds. Refusal rolls all reservations back. Limiter failure
callbacks run after releasing the memory lock too. Native length is published
before the generation used to invalidate other agents' fixed buffer caches.
Only the currently executing Store's private growth global is signalled. A
foreign allocation never writes a pointer into a destroyed or concurrent Store.

## Presence investigation

The first release candidate (`d00b98e7`) measured +0.438% empty-script and
-0.066% warm-page instructions against `6a993e8a`, 151 alternating pairs on CPU 3.
The 0.05% empty budget failed. Phase counters assigned about 88k instructions to
native runtime loading, before JS; top-level empty execution was essentially
unchanged. Both runtimes declare exactly 1,031 types, 6,166 defined functions,
1,809 globals and 56 function imports, with identical exports and data. The only
changed type is the existing SAB record's extra i32 backing selector. There is
no new eager host import, table, allocation owner or namespace initialization.

A diagnostic ran the reference's trusted runtime image through the candidate
binary and retained the loading delta. It was used only for the empty control,
never for feature correctness. This separates native loader code generation
from the changed guest record and accessor bodies. The fixed-period sample was
too sparse to assign a 0.4% delta to individual routines; phase counts and the
annotated path were the useful evidence.

The loader was doing stable work repeatedly: a registry read-lock per trampoline
mapping, repeated writes for concrete signatures sharing the same top-reference
trampoline, and a grow/replace/result protocol while deserializing map slots
that the sequence hint had already initialized. These are now a batched read
lock, one mapping per trampoline, and direct pre-sized writes. Unknown or short
size hints retain the fallible general insertion path. The trampoline builder's
self-mapping invariant is checked in debug builds. De-duplication also checks
Engine-local type IDs: equal signatures in different recursion groups or shared
type domains keep the general mapping. No host-call lookup is made slower. Intermediate empty/page results were +0.219%/-0.108% after batching and
+0.148%/-0.118% after de-duplication (51 alternating pairs each). Final receipts
follow below.

The fixed wrapper captures native length and generation under one allocation
read lock. This prevents a racing grow from pairing a new length with an old
cache generation. Existing-buffer hits and typed-array elements need no such
lock. A small view can retain its entire backing, up to the per-memory limit.

Explicit cluster attachment also counts native-only agents and installs their
CanBlock policy before any raw native wait; repeated attachment counts once and
Store teardown releases membership. Generic hosts are nonblocking by default.
A storage override using `SharedMemoryState::default()` retains legacy worker
semantics and must call the policy setter before entering a window agent.

The final compact representation keeps the original five-field SAB record.
Bit 0 of its existing growable word is the growability flag; bits 8 and above
hold the backing selector. Every growability test masks bit 0. This restores
the copying collector's original 32-byte record, rather than the intermediate
40-byte six-field record (12-byte header, 8-byte allocation alignment).

Shared wait policy and the current-store growth-signal pointer live in a lazy
process table keyed by the unique Store ID, with one 16-byte payload per live
configured Store plus hash-table overhead. Entries are removed before Store
globals are freed; capacity shrinks with live membership and empties completely
when the final record is removed. It stores no GC roots. Reads release its lock
before touching the currently borrowed Store's global. No backing holds another
Store's pointer. The hot Store layout gains no field, and no table is allocated
before shared use or explicit nonblocking configuration. Private-memory setup
does not register a shared-growth signal. Ordinary element and atomic accesses
never look up this table; waits and actual grows do.

The Float64 shared fallback reuses the existing storage root rather than add a
GC-reference local to the ordinary element path. Ready timer/promise polling
returns before creating a blocking-budget clock; actual parks still charge
elapsed time before consuming a settlement. The ordinary clock operation
bypasses wait dispatch.

Failed accessor exposure is also bounded. Once a backing's exposure attempt
fails, further getters fail cleanly without installing another helper instance.
This applies to a table-growth refusal by an embedding limiter too. The Store
must be recreated to retry that backing's failed exposure. Successful exposure
and ordinary shared buffers retain their usual behavior; the regression makes
100 failed retries and verifies no further limiter allocation checks occur.

An attempted optimization that selected the old trampoline registrar for fewer
than 128 declared types did not improve the warm-page result and was removed.
A second experiment initialized slots only on insertion instead of pre-sizing
the trampoline map. It also regressed presence: +0.057% empty and +0.185% page,
against +0.016%/+0.165% before the final experiments, so it was reverted. The
checked batched registrar and pre-sized map remain; their Engine-ID fallback is
unchanged. Neither rejected experiment is part of the final implementation.

## Final verification and measurement receipts

Reference: main `f3e4ee38`, built separately with the same release command. The final production binary is built at `c0848a39`; subsequent changes are tests and this document. All builds retained the wrapper's default 4 GiB cap. The final release build took 504.17 seconds.

WPT snapshot `daaca7cb`, `--include-esm`, one job, the realm helper, and host-declared `application/wasm` metadata for the fixture files (the contract in wasm-esm.md). Initial main `c5519b19` was 1,262/55; the newer reference includes the separately landed ESM work and is 1,295/30. The table compares the latter reference to this branch.

| Directory | Main passed/failed | Branch passed/failed | Remaining reason |
| --- | ---: | ---: | --- |
| . | 286/2 | 286/2 | Two stale IDL prototype expectations contradict ModuleSource inheritance; Node also reproduces them. |
| constructor | 347/0 | 347/0 | None. |
| esm-integration | 35/0 | 35/0 | None. |
| exception | 22/0 | 22/0 | None. |
| function | 16/0 | 16/0 | None. |
| functions | 0/0 | 0/0 | Three HTML window.open / entry / incumbent-settings harness files cannot run in the server shim. |
| gc | 36/0 | 36/0 | None. |
| global | 145/0 | 145/0 | None. |
| instance | 142/0 | 142/0 | None. |
| js-string | 46/0 | 46/0 | None. |
| jspi | 1/20 | 1/20 | JSPI is a separate agent's work. |
| memory | 64/8 | 72/0 | None. |
| module | 49/0 | 49/0 | None. |
| table | 95/0 | 95/0 | None. |
| tag | 11/0 | 11/0 | None. |
| **Total** | **1295/30** | **1303/22** | |

An assertion-name comparison of every old PASS against the new logs found no lost passing assertions. Shared memory is 72/0, from 64/8; there are no memory setup failures.

### Presence

151 alternating pairs on CPU 3, warm caches, default tier-up policy, `instructions:u`. These counters include process startup. The host was busy: load ranged 5.52–6.70 during these measurements; elapsed times are not presented as quiet-host measurements.

| Program | Main median instructions | Branch median instructions | Paired median delta | Bootstrap 95% interval |
| --- | ---: | ---: | ---: | ---: |
| empty | 21,861,610 | 21,881,007 | +0.09092% | [+0.08760%, +0.09374%] |
| page | 122,284,898 | 122,524,889 | +0.19529% | [+0.19452%, +0.19705%] |

**The 0.05% presence requirement is not met. This is a landing blocker, despite the broader gate passing.** The final compact representation saves record bytes and removes feature fields from StoreOpaque, but its presence measurement is +0.091% empty / +0.195% page. The previous six-field cold-state build was -0.014% / +0.163%; the rejected sparse-slot experiment was +0.057% / +0.185%. These are distinct binaries, not averaged together. The final seven-pair phase-counter probe assigns +12,792 empty-script instructions to runtime loading and +2,401 to instantiation; top-level empty execution adds +1,541. For the page it assigns +14,141 to runtime loading, +11,700 to program loading, +3,631 to instantiation, and +214,043 to top-level execution. The earlier six-field build also regressed a control page with WebAssembly probes removed; that control was not remeasured after packing. Neither native Store layout nor record compactness resolved the page execution delta. Its exact hot-symbol attribution remains unfinished.

### Typed arrays and Atomics

CPU 3, five alternating repetitions, generated 4,096-element loops, 120 measured passes minus the zero-pass driver. Values are instructions per element iteration: one read and one write, or one Atomics.add plus Atomics.load. Whole-program native execution; compilation and common startup are removed by subtraction. AB and ordinary SAB both have reference measurements; Wasm SAB was unavailable on main.

| Loop | Main | Branch |
| --- | ---: | ---: |
| atomic-ordinary | 3005.6260 | 2996.6229 |
| atomic-shared | 3539.7197 | 3532.7254 |
| atomic-wasm | unavailable | 3650.6624 |
| f64-ordinary | 803.3455 | 803.3396 |
| f64-shared | 936.4316 | 937.4327 |
| f64-wasm | unavailable | 1055.3801 |
| u8-ordinary | 630.6379 | 630.6283 |
| u8-shared | 1576.7258 | 1583.7302 |
| u8-wasm | unavailable | 1701.6771 |

The per-backing path stays in Wasm, including memory.size for growable views; there is no per-element Rust call, allocation, root registration or payload copy. A foreign backing adds a checked indirect accessor call. Ordinary AB paths retain their existing storage funnels. Backing selection on ordinary SABs adds masks/selection work; the table reports its measured cost rather than assuming it is free.

### Shared workload directory

The default asynchronous tier-up sweep is retained under target/wasm-shared-memory/wl. Its three-repetition medians were not stable comparisons: TypeScript reference work ranged 18.7–27.1B instructions and Terser 11.9–20.2B, with similar spread on the candidate. The controlled sweep below sets FERROSCRIPT_TIER_ASYNC=0 on both engines, retaining tier-up at the normal threshold. It uses three alternating work-minus-zero pairs per workload on CPU 3. No suite or workload source was modified.

| Workload | Main instructions | Branch instructions | Delta |
| --- | ---: | ---: | ---: |
| app-async | 8,358,546,152 | 8,359,065,634 | +0.0062% |
| app-classes | 9,526,798,384 | 9,528,498,284 | +0.0178% |
| app-eventloop | 6,056,424,634 | 6,056,298,468 | -0.0021% |
| app-functional | 13,985,415,408 | 13,985,146,966 | -0.0019% |
| app-generators | 43,377,554,596 | 43,377,007,815 | -0.0013% |
| app-json | 14,738,538,794 | 14,738,389,115 | -0.0010% |
| app-mapset | 8,259,960,063 | 8,263,159,204 | +0.0387% |
| app-number | 12,222,367,615 | 12,243,707,035 | +0.1746% |
| app-objects | 9,354,265,445 | 9,354,193,671 | -0.0008% |
| app-templating | 8,769,325,087 | 8,769,173,807 | -0.0017% |
| app-text | 7,536,111,416 | 7,536,027,569 | -0.0011% |
| app-vdom | 8,089,159,441 | 8,088,992,581 | -0.0021% |
| micro-int-math | 2,431,999,355 | 2,432,005,796 | +0.0003% |
| octane-earley-boyer | 8,910,313,655 | 8,910,138,157 | -0.0020% |
| octane-pdfjs | 15,914,761,110 | 15,914,592,138 | -0.0011% |
| octane-typescript | 18,960,898,133 | 18,960,220,552 | -0.0036% |
| tooling-acorn | 11,393,784,378 | 11,393,437,152 | -0.0030% |
| tooling-babel-parser | 10,616,752,831 | 10,616,338,633 | -0.0039% |
| tooling-prettier | 15,013,267,108 | 15,012,688,595 | -0.0039% |
| tooling-terser | 9,877,557,038 | 9,876,228,430 | -0.0135% |
| zoo-crypto | 4,554,168,580 | 4,554,132,966 | -0.0008% |
| zoo-deltablue | 10,174,072,472 | 10,173,959,379 | -0.0011% |
| zoo-navier-stokes | 8,300,050,125 | 8,299,936,387 | -0.0014% |
| zoo-raytrace | 7,120,339,188 | 7,121,671,064 | +0.0187% |
| zoo-richards | 7,651,104,255 | 7,651,072,689 | -0.0004% |
| zoo-richards-inl | 5,542,502,210 | 5,542,478,697 | -0.0004% |
| zoo-splay | 10,240,725,848 | 10,240,670,483 | -0.0005% |

Workload driver failures: [].

### Anonymous memory

RssAnon, KiB, sampled from the exact spawned CLI PID, with the exact script warmed in a separate process first. Each case holds LIVE and RELEASED for two seconds; medians use the 1.3–1.8 second windows, after the CLI's one-second allocator dirty decay. Two explicit collections occur before each marker. Count 0 initializes the same backing through a zero-size anchor; count 64 commits and touches 64 × 1 MiB. Peak includes first-use compilation. These are process-level resident anonymous bytes, not logical live-byte counts and not whole-process RSS.

| Backing / count | Main LIVE / RELEASED / peak | Branch LIVE / RELEASED / peak |
| --- | ---: | ---: |
| shared / 0 | 5704.0 / 5276.0 / 5704 | 5712.0 / 5308 / 5712 |
| shared / 64 | 71284.0 / 70860.0 / 71284 | 71272.0 / 70872 / 71272 |
| private / 0 | 6476.0 / 6164.0 / 6476 | 6488.0 / 6176.0 / 6488 |
| private / 64 | 72256 / 71964 / 72256 | 72264 / 71968.0 / 72264 |
| wasm / 0 | unavailable | 7128.0 / 6272.0 / 7128 |
| wasm / 64 | unavailable | 72932.0 / 72200 / 72932 |

The payload has one native allocation: views and agent transfer do not allocate another payload. Native Wasmtime definitions/accessors/prototype roots have Store lifetime; dropping JS wrappers alone does not reclaim the native payload. The ordinary SAB allocator also retains committed linear-memory capacity for reuse. Small views can therefore retain a whole backing. All of these costs remain subject to the documented bounds; Store teardown is the reclamation boundary.

### Landing gate: every comparison metric

The repository gate compares the final release CLI with the reference on CPUs 2,3, with score budget 5%, compile budget 15%, instruction budget 3%, and output budget 2%. Runtime RSS is reported by the gate but is not a stable anonymous-memory metric; the RssAnon probe above is the memory receipt.

| Metric | Main | Branch | Change | Result |
| --- | ---: | ---: | ---: | --- |
| string-append.scaling | 4 | 3.99551 | -0.112% | pass |
| minimal.compile_seconds | 0.237944 | 0.24306 | +2.150% | pass |
| minimal.compile_instructions | 2.17438e+09 | 2.18296e+09 | +0.395% | pass |
| minimal.wasm_bytes | 1.04227e+06 | 1.04339e+06 | +0.108% | pass |
| minimal.compile_page_faults | 21044 | 21239 | +0.927% | pass |
| minimal.compile_peak_rss_kib | 115968 | 116708 | +0.638% | pass |
| raytrace.instructions | 8.63677e+08 | 8.63851e+08 | +0.020% | pass |
| raytrace.score | 6579 | 6667 | +1.338% | pass |
| raytrace.compile_seconds | 0.297043 | 0.291811 | -1.761% | pass |
| raytrace.compile_instructions | 2.80523e+09 | 2.80538e+09 | +0.005% | pass |
| raytrace.wasm_bytes | 1.58857e+06 | 1.58969e+06 | +0.071% | pass |
| raytrace.compile_page_faults | 19563 | 19656 | +0.475% | pass |
| raytrace.compile_peak_rss_kib | 108808 | 110412 | +1.474% | pass |
| raytrace.run_peak_rss_kib | 25460 | 25876 | +1.634% | pass |
| richards.instructions | 6.57452e+08 | 6.57452e+08 | -0.000% | pass |
| richards.score | 3318 | 3474 | +4.702% | pass |
| richards.compile_seconds | 0.287461 | 0.286634 | -0.288% | pass |
| richards.compile_instructions | 2.67784e+09 | 2.67806e+09 | +0.008% | pass |
| richards.wasm_bytes | 1.55237e+06 | 1.55349e+06 | +0.072% | pass |
| richards.compile_page_faults | 18783 | 18784 | +0.005% | pass |
| richards.compile_peak_rss_kib | 106688 | 105924 | -0.716% | pass |
| richards.run_peak_rss_kib | 23568 | 23568 | +0.000% | pass |
| navier-stokes.instructions | 1.60322e+09 | 1.6032e+09 | -0.001% | pass |
| navier-stokes.score | 7296 | 7310 | +0.192% | pass |
| navier-stokes.compile_seconds | 0.294156 | 0.294581 | +0.144% | pass |
| navier-stokes.compile_instructions | 2.70555e+09 | 2.70518e+09 | -0.014% | pass |
| navier-stokes.wasm_bytes | 1.55301e+06 | 1.55414e+06 | +0.072% | pass |
| navier-stokes.compile_page_faults | 18755 | 18657 | -0.523% | pass |
| navier-stokes.compile_peak_rss_kib | 105824 | 106532 | +0.669% | pass |
| navier-stokes.run_peak_rss_kib | 23568 | 23888 | +1.358% | pass |
| deltablue.instructions | 8.42286e+08 | 8.42287e+08 | +0.000% | pass |
| deltablue.score | 3293 | 3336 | +1.306% | pass |
| deltablue.compile_seconds | 0.32847 | 0.302219 | -7.992% | pass |
| deltablue.compile_instructions | 2.75881e+09 | 2.75882e+09 | +0.000% | pass |
| deltablue.wasm_bytes | 1.57495e+06 | 1.57607e+06 | +0.071% | pass |
| deltablue.compile_page_faults | 19476 | 19502 | +0.133% | pass |
| deltablue.compile_peak_rss_kib | 109024 | 109408 | +0.352% | pass |
| deltablue.run_peak_rss_kib | 27544 | 26924 | -2.251% | pass |
| splay.instructions | 6.4348e+08 | 6.43476e+08 | -0.001% | pass |
| splay.score | 7376 | 7147 | -3.105% | pass |
| splay.compile_seconds | 0.300802 | 0.296148 | -1.547% | pass |
| splay.compile_instructions | 2.57166e+09 | 2.57203e+09 | +0.015% | pass |
| splay.wasm_bytes | 1.11425e+06 | 1.11537e+06 | +0.101% | pass |
| splay.compile_page_faults | 18263 | 18350 | +0.476% | pass |
| splay.compile_peak_rss_kib | 105136 | 105684 | +0.521% | pass |
| splay.run_peak_rss_kib | 263808 | 263760 | -0.018% | pass |
| crypto.instructions | 7.73065e+08 | 7.73024e+08 | -0.005% | pass |
| crypto.score | 3911 | 3776 | -3.452% | pass |
| crypto.compile_seconds | 0.369892 | 0.379093 | +2.487% | pass |
| crypto.compile_instructions | 3.12022e+09 | 3.12166e+09 | +0.046% | pass |
| crypto.wasm_bytes | 1.6865e+06 | 1.68762e+06 | +0.066% | pass |
| crypto.compile_page_faults | 21464 | 21444 | -0.093% | pass |
| crypto.compile_peak_rss_kib | 116668 | 115968 | -0.600% | pass |
| crypto.run_peak_rss_kib | 24856 | 26108 | +5.037% | pass |

Additional raw gate values (including setup/native compilation, all time/score summaries, and string-append samples) are retained in target/wasm-shared-memory/gate.json. Gate failures: [].

### Final checks

| Check | Exit | Seconds | Started UTC |
| --- | ---: | ---: | --- |
| js-regressions | 0 | 546.929 | 2026-11-16T22:24:19.039660+00:00 |
| lib | 0 | 338.483 | 2026-11-16T22:34:43.284881+00:00 |
| cli | 0 | 102.643 | 2026-11-16T22:40:21.768719+00:00 |
| corpus-2 | 0 | 662.472 | 2026-11-16T22:42:04.412555+00:00 |
| corpus-inf | 0 | 106.799 | 2026-11-16T22:53:06.885108+00:00 |
| realm-build | 0 | 16.778 | 2026-11-16T22:54:53.684511+00:00 |
| wpt | 0 | 33.303 | 2026-11-16T22:55:10.462750+00:00 |
| fixtures | 0 | 25.92 | 2026-11-16T22:55:43.766368+00:00 |
| agents | 0 | 0.077 | 2026-11-16T22:56:09.687149+00:00 |
| kernels | 0 | 64.083 | 2026-11-16T22:56:09.764894+00:00 |
| wl-sync | 0 | 287.567 | 2026-11-16T22:57:13.848503+00:00 |
| memory-settled | 0 | 92.497 | 2026-11-16T23:02:01.416271+00:00 |
| gate | 0 | 239.715 | 2026-11-16T23:03:33.913684+00:00 |

All checks run one at a time in foreground timeout commands inside 24 GiB / no-swap scopes. No Test262 run, stash, push, unit/cgroup signalling or process-name signalling occurred. The final test-only epoch-hook regression respects StoreHookState's read-only context restriction. Thread operators fail the non-collecting inference closed; the wait builtin is an ordinary call safepoint, so its live references and transitive callers retain stack maps. The hook can notify outside wait-list locks but cannot call gc or re-enter Wasm through this API.

Remaining work: fix the narrow presence regression before landing; Memory-object structured cloning and cross-process transport remain outside this slice (buffer transport is implemented); dynamic mutable limiter callbacks are intentionally current-Store only, while every attached Store's fixed quotas are enforced transactionally. JSPI and the three browser-only harness files are not part of this branch. The two stale IDL assertions are the documented upstream specification/snapshot conflict.

The broad checks above passed 879 JavaScript regressions, 631 library tests
(31 ignored), and 28 CLI tests. The final library run includes 19 shared-memory
checks. Both encoded interpreter corpora passed 1,758 cases: threshold 2 had
131,627 interpreter entries / 9,366 compilations; interpreter-only had
26,702,223 entries / zero compilations. All 48 Wasm fixtures passed in each of
native, threshold-2 and interpreter-only modes, 144 runs. The gate passed all
54 comparison metrics. Its load-1 was 5.08 at start and 5.65 at completion on
this 32-logical-CPU host; instruction counts remain the primary performance
receipt. The pinned Node 24 fixture output is unchanged.

The controlled workload sweep ranges from -0.01345% (Terser) to +0.17459%
(app-number); 26 of 27 are within +0.05%. TypeScript is -0.00357%, Terser
-0.01345%, and app-eventloop -0.00208%. The app-number increase is another
small recurring cost to investigate alongside page startup. A possible next
experiment is outlining the existing SAB fallback from common numeric/property
funnels into existing shared helpers, checking generated inlining and register
allocation first. This is an unproven hypothesis, not the attribution of the
current regression. Cross-backing raw bulk copies also retain a Wasm byte-loop
fallback with two accessor calls per byte; same-backing copyWithin/fill use
memory.copy/memory.fill, and GC-byte-array copies use the existing bulk helper.
A bounded multi-memory copy-adapter cache could improve the cross-backing case.

### Exact additive Rust API surface

No existing public API signature changed, including the realm-aware policy hook.
The following signatures are new (types are from ferroscript::embedding,
wasmtime and std; Result is anyhow::Result):

```rust
Host::shared_memory_state(&mut self) -> &mut SharedMemoryState // default provided
fn enable_shared_memory<T: Host>(&mut Store<T>, Instance) -> Result<()>
fn set_shared_memory_can_block<T: Host>(impl AsContextMut<Data=T>, bool)
SharedMemoryCluster::new(&Engine) -> Result<Self>
SharedMemoryCluster::attach<T: Host>(&self, &mut impl AsContextMut<Data=T>) -> Result<()>
SharedMemoryCluster::close(&self)
SharedBufferTransfer::from_buffer<T: Host>(&mut impl AsContextMut<Data=T>, Instance, Rooted<AnyRef>) -> Result<Self>
SharedBufferTransfer::to_buffer<T: Host>(&self, &mut impl AsContextMut<Data=T>, Instance) -> Result<OwnedRooted<AnyRef>>
SharedBufferTransfer::cluster(&self) -> SharedMemoryCluster
SharedBufferTransfer::wasm_memory(&self) -> Option<SharedMemory>
SharedMemoryState::set_waker(&mut self, Arc<dyn Fn()+Send+Sync>) -> Result<()>
SharedMemoryState::has_ready_waiters(&self) -> bool
SharedMemoryState::next_wait_deadline(&self) -> Option<Instant>
```

The helper APIs attach native workers before their first wait. Hosts that run
raw Wasmtime modules outside this service still own their raw-memory queue and
budget setup. Generic Ferroscript hosts default to nonblocking agents; CLI
workers keep their existing blocking default. Embedders implementing the raw
host contract themselves need the selector/length/growth protocol described
above plus the unified native queue, cancellation and quota integration.

## Presence and ordinary-buffer follow-up

The follow-up runtime inventory against `f3e4ee38` is byte-identical in its type,
import, function-signature, table, memory, tag, global, export, element and data
sections: **zero additional canonical types, function exports, globals, imports
or data bytes** remain. The changed section is code. The foreign selector table,
accessor modules, backing owners, cluster membership and native Store policy map
already wait for shared use; they remain absent in an unused Store. The CLI's
pre-existing clock/ordinary-SAB host entries remain its bootstrap contract.

One eager allocation did remain: the ordinary shared-state settlement `Arc`
had acquired the event-loop waker. It is now absent until a wait, timer or an
explicit `set_waker` needs it; idle polling and clocks allocate nothing. No
queue, condition variable or callback storage is held by an unused Store.

Fixed-period native profiles and annotated function-location lookup exposed
another recurring startup cost. Each runtime `ref.func`/lazy function wrapper
performed general function-key decomposition and a namespace-table search,
although core-module defined functions use the first dense namespace. A guarded
lookup checks that exact namespace and its range and indexes mapped immutable
locations directly. Sparse keys, components, missing namespaces, holes and
out-of-range indices retain the general lookup. No retained map/cache or binary
format change is introduced. This removes about 240k startup instructions; it
also offsets the residual code-generation variation of the shared-memory build.
The page's unchanged hot runtime bodies are identical apart from relocations;
the earlier top-level counter delta alone did not identify added JS work.

Typed-array views now cache the immutable element-width/backing opcode in spare
high bits of `length_tracking`. Construction, species/subarray creation and
transport recompute it for the destination buffer. No field/type was added.
Element operations shift the existing flags instead of rereading the backing
record, masking its selector and combining it with the decoded element width.
Kind/identity comparisons exclude the cached bits. The general fallback still
checks live growable bounds and retains the backing through its buffer owner.

Initial follow-up counters (151 alternating pairs, CPU 3, release, warm caches,
default tier-up) are **−1.010% empty / −0.008% page** against main, compared with
**+0.091% / +0.195%** before. Host load was 9–11; these are instruction counts,
not quiet-host timing claims. The final merged-main receipts below supersede
these preliminary counters. Ordinary SAB Uint8Array read/write iterations fell
from 1,583.7 to 1,555.7 instructions (main 1,576.7); full final tables follow.

The final audit additionally defers the shared-buffer typed helper and four
shared globals out of ordinary WebAssembly service initialization. One bounded
boxed record is resolved only on shared use. The typed helper comes from an
existing helper's defining instance (including separately linked kernels);
the four backing globals come from the agent's core runtime, or that defining
instance for whole programs. No extra cold instance handle is retained. Private
modules therefore neither resolve nor root shared service metadata. Length and
element-size checks also reuse the view's cached width, benefiting ordinary
buffers.

### Final merged-main follow-up receipt

Reference: `49bce6c5`. Candidate functional source: `1519895d`; release SHA-256 `4f0cd74f76e2b743e1b96f62da00cbd606cf252a8883b8abb75301a95dbf8572`. Builds used the default 4 GiB wrapper cap. Logs and raw counters are under `target/wasm-shared-followup/`. Main's realm-retention change merged cleanly; its disposable-cache changes coexist with the agent-owned backing/wait tables. All 20 shared-memory native tests and the realm-retention/collection library tests pass.

The final inventory repeats the byte-identical non-code-section result against
this reference. The code section grows from 1,444,519 to 1,445,509 bytes; canonical
types, exports, globals, imports and data remain unchanged. Phase counters place
about 237k saved instructions in instantiation and 130k in runtime loading.

Presence: 151 alternating pairs on CPU 3, warm tiered page, default tier threshold. Instructions are primary; the host was busy and no quiet-host timing claim is made. Previous blocker results were +0.091% empty / +0.195% page.

| Program | Main instructions | Candidate instructions | Paired change | Bootstrap 95% interval |
| --- | ---: | ---: | ---: | ---: |
| empty | 21,576,856 | 21,204,767 | -1.72610% | [-1.73099%, -1.72071%] |
| page | 122,153,904 | 121,761,681 | -0.32130% | [-0.32228%, -0.32009%] |

Presence host one-minute load range: 4.55–5.02. Both upper confidence bounds are below +0.05%.

Typed-array measurements: native whole-program loops, CPU 3, five alternating work-minus-zero pairs, 4,096 elements × 120 passes after four warm passes. Each iteration is one read plus one write, or an Int32 Atomics.load plus Atomics.store; these are **instructions per element iteration**, not per individual access. Float64 Atomics are invalid and are not benchmarked.

| Backing | Uint8 read/write | Float64 read/write | Int32 atomic load/store |
| --- | ---: | ---: | ---: |
| ArrayBuffer (main) | 630.64 | 803.34 | 3016.63 |
| cluster SAB (main) | 1576.72 | 936.43 | 3550.73 |
| ArrayBuffer (after) | 632.64 | 803.35 | 2985.63 |
| cluster SAB (after) | 1497.73 | 934.44 | 3455.73 |
| cluster SAB after foreign exposure (after) | 1523.68 | 960.38 | 3533.67 |
| Wasm SAB (after) | 1615.67 | 1052.38 | 3625.67 |

The previous cluster Uint8 loop was 1,583.7 instructions versus main's 1,576.7 (+7 per read/write iteration). The selector record load, mask/OR and preservation across width/bounds checks were recurring opcode preparation. View construction now computes both width and selector once. No payload copying, new GC fields or per-element Rust call/root is added. The mixed-store router retains one predictable selector branch and the original cluster accessor body. Mixed-store Float64 read/write remains about 26 instructions above the ordinary cluster-only path because the router changes frame/register setup; Uint8 and atomic mixed-store iterations stay below main. Ordinary ArrayBuffer Uint8 remains two instructions per iteration above main; Float64 is unchanged.

The complete loop/helper disassemblies stay under `target/wasm-shared-followup/`. Representative generated x86 opcode preparation (register names vary with the surrounding path):

```asm
; before: preserve/re-read record.growable, decode width, then combine
mov    0x1c(%r13,%r10,1), %ecx
; omitted: width tests/branches select %edx, then call setup
and    $0xffffff00, %ecx
or     %ecx, %edx
; after: flags were already loaded for view validation
mov    %r12, %rdx
sar    $0xc, %edx
; store adds opcode 4; address/bounds and call remain
```

The final cached length/element-size helpers use `(flags >> 12) & 3` rather than decoding the kind again. Kind equality ignores the cache; clone/subarray/species/transport recompute it from the destination backing. Both view records retain the existing 32-byte GC layout.

Conformance uses pinned WPT daaca7cb, `--include-esm`, the MIME manifest and the freshly built realm helper. No previous PASS assertion was lost.

| Directory | Previous shared-memory branch pass/fail | Current pass/fail |
| --- | ---: | ---: |
| . | 286/2 | 286/2 |
| constructor | 347/0 | 347/0 |
| esm-integration | 35/0 | 35/0 |
| exception | 22/0 | 22/0 |
| function | 16/0 | 16/0 |
| functions | 0/0 | 0/0 |
| gc | 36/0 | 36/0 |
| global | 145/0 | 145/0 |
| instance | 142/0 | 142/0 |
| js-string | 46/0 | 46/0 |
| jspi | 1/20 | 1/20 |
| memory | 72/0 | 72/0 |
| module | 49/0 | 49/0 |
| table | 95/0 | 95/0 |
| tag | 11/0 | 11/0 |

Total **1,303 passed / 22 failed**; memory **72/0**. Remaining failures are the separate JSPI group (20) and two stale IDL assertions. The three browser-HTML harness files remain the documented runner limitation.

Final foreground checks (each under a 24 GiB/no-swap scope and timeout):

| Check | Exit | Seconds |
| --- | ---: | ---: |
| fixtures | 0 | 25.80 |
| presence | 0 | 40.31 |
| js-regressions | 0 | 373.24 |
| lib | 0 | 190.91 |
| cli | 0 | 66.16 |
| corpus-2 | 0 | 595.77 |
| corpus-inf | 0 | 107.23 |
| realm-build | 0 | 2.32 |
| wpt | 0 | 33.75 |
| agents | 0 | 0.11 |
| kernels | 0 | 121.22 |
| wl-sync | 0 | 238.53 |
| memory-settled | 0 | 92.30 |
| gate | 0 | 411.00 |

Anonymous memory uses RssAnon after a two-second idle window. The 64 case holds 64 × 1 MiB plus a zero-length anchor. Native definitions remain Store-owned until teardown. The removed cold allocation is sub-page; RssAnon cannot resolve it. This experiment tests payload retention and copying.

| Engine/backing | MiB payload | LIVE KiB | Dropped wrappers + GC KiB |
| --- | ---: | ---: | ---: |
| baseline shared | 0 | 5684.0 | 5268.0 |
| candidate shared | 0 | 5664 | 5260.0 |
| baseline private | 0 | 6424.0 | 6108.0 |
| candidate private | 0 | 6412 | 6092.0 |
| candidate wasm | 0 | 7064.0 | 6216.0 |
| baseline shared | 64 | 71244.0 | 70832.0 |
| candidate shared | 64 | 71244.0 | 70852.0 |
| baseline private | 64 | 72184.0 | 71888 |
| candidate private | 64 | 72196.0 | 71900 |
| candidate wasm | 64 | 72868.0 | 72140.0 |

Shared-bench WL: CPU 3, normal tier threshold with synchronous installation on both binaries, three alternating work-minus-zero pairs. These counters exclude setup and avoid background-install timing choosing the executing tier.

| Workload | Main instructions | Candidate instructions | Change |
| --- | ---: | ---: | ---: |
| app-async | 8,358,871,449 | 8,361,033,178 | +0.02586% |
| app-classes | 9,526,573,118 | 9,529,430,430 | +0.02999% |
| app-eventloop | 6,056,744,520 | 6,057,223,740 | +0.00791% |
| app-functional | 13,986,183,466 | 13,988,426,774 | +0.01604% |
| app-generators | 43,382,378,868 | 43,399,582,389 | +0.03966% |
| app-json | 14,738,988,098 | 14,741,119,151 | +0.01446% |
| app-mapset | 8,260,199,850 | 8,263,855,473 | +0.04426% |
| app-number | 12,223,349,590 | 12,250,705,871 | +0.22380% |
| app-objects | 9,353,836,244 | 9,354,860,373 | +0.01095% |
| app-templating | 8,769,889,789 | 8,771,513,924 | +0.01852% |
| app-text | 7,536,217,314 | 7,537,156,483 | +0.01246% |
| app-vdom | 8,089,186,216 | 8,090,129,906 | +0.01167% |
| micro-int-math | 2,431,987,234 | 2,432,008,045 | +0.00086% |
| octane-earley-boyer | 8,925,049,565 | 8,925,890,516 | +0.00942% |
| octane-pdfjs | 15,915,097,198 | 15,925,625,548 | +0.06615% |
| octane-typescript | 18,968,698,453 | 18,968,320,486 | -0.00199% |
| tooling-acorn | 11,394,142,593 | 11,394,563,941 | +0.00370% |
| tooling-babel-parser | 10,627,464,798 | 10,627,365,259 | -0.00094% |
| tooling-prettier | 15,018,546,898 | 15,019,346,748 | +0.00533% |
| tooling-terser | 9,877,756,142 | 9,877,999,171 | +0.00246% |
| zoo-crypto | 4,554,267,031 | 4,554,261,393 | -0.00012% |
| zoo-deltablue | 10,175,335,416 | 10,175,458,821 | +0.00121% |
| zoo-navier-stokes | 8,300,047,585 | 8,301,303,456 | +0.01513% |
| zoo-raytrace | 7,122,421,259 | 7,125,378,043 | +0.04151% |
| zoo-richards | 7,651,353,673 | 7,651,306,974 | -0.00061% |
| zoo-richards-inl | 5,542,733,580 | 5,542,706,852 | -0.00048% |
| zoo-splay | 10,247,217,297 | 10,247,348,828 | +0.00128% |

Diagnostic phase counters: seven alternating pairs, CPU 3, LD_PRELOAD phase reporter on both binaries.

| Program/phase | Main | Candidate | Delta |
| --- | ---: | ---: | ---: |
| empty: command complete (process exit) | 83,556 | 82,307 | -1,249 |
| empty: engine | 205,936 | 205,780 | -156 |
| empty: guest entered | 69,325 | 69,326 | +1 |
| empty: instantiate | 3,793,419 | 3,556,407 | -237,012 |
| empty: program native | 540,890 | 536,886 | -4,004 |
| empty: runtime native | 11,790,272 | 11,659,725 | -130,547 |
| empty: stores retained (process exit) | 77,085 | 76,872 | -213 |
| empty: top level | 4,066,604 | 4,065,792 | -812 |
| page: command complete (process exit) | 82,808 | 83,840 | +1,032 |
| page: engine | 1,409,203 | 1,408,363 | -840 |
| page: guest entered | 69,325 | 69,326 | +1 |
| page: instantiate | 3,785,825 | 3,548,116 | -237,709 |
| page: program native | 13,802,943 | 13,798,692 | -4,251 |
| page: runtime native | 11,774,473 | 11,644,196 | -130,277 |
| page: stores retained (process exit) | 77,801 | 77,518 | -283 |
| page: top level | 90,374,976 | 90,351,930 | -23,046 |

Before the late Intl merge, the first c0e76e0a gate failed Navier–Stokes score (−7.18%) and DeltaBlue score (−7.45%) during host load up to 33, with instruction deltas +0.0203% and +0.0043%. Within-run score ranges overlapped widely (Navier reference 3703–6446, candidate 3540–5983; DeltaBlue reference 2067–2900, candidate 2281–2684). That receipt remains in gate.json.before-ledger-refresh. The refreshed c0e76e0a gate then passed all 54 metrics (preserved in c0-receipt/). The first post-Intl gate passed 53/54 metrics: Splay score was −7.90% (7954 to 7326), while instructions were +0.00017%; reference scores ranged 6462–7954 and candidate 6943–7326. That complete receipt is preserved as gate.json.49bce6c5-first. The tables below are the unchanged-binary confirmation against 49bce6c5 using 11 alternating timing repetitions instead of five; thresholds were not weakened.


The regression suite has 884 passes; lib 643 passes/31 ignored; CLI 28 passes. Fixture coverage is 49 files × three modes = 147. Corpus: threshold two 1768 cases, 131665 entries, 9384 compilations, 0 failures; interpreter-only 1768 cases, 26742701 entries, 0 compilations, 0 failures. No Test262 run, push, or unit/cgroup/process-name signalling was used.

Gate: all metrics below pass. Peak-RSS gate metrics are reproduced as gate data; the anonymous-memory experiment separately uses RssAnon.

| Metric | Main | Candidate | Change |
| --- | ---: | ---: | ---: |
| string-append.scaling | 4 | 3.995905 | -0.102% |
| minimal.compile_seconds | 0.245677 | 0.24351 | -0.882% |
| minimal.compile_instructions | 2.175718e+09 | 2.18525e+09 | +0.438% |
| minimal.wasm_bytes | 1042932 | 1043887 | +0.092% |
| minimal.compile_page_faults | 21026 | 21077 | +0.243% |
| minimal.compile_peak_rss_kib | 116512 | 116224 | -0.247% |
| raytrace.instructions | 8.636216e+08 | 8.641591e+08 | +0.062% |
| raytrace.score | 6761 | 6694 | -0.991% |
| raytrace.compile_seconds | 0.292198 | 0.289425 | -0.949% |
| raytrace.compile_instructions | 2.807281e+09 | 2.807366e+09 | +0.003% |
| raytrace.wasm_bytes | 1589231 | 1590186 | +0.060% |
| raytrace.compile_page_faults | 19729 | 19703 | -0.132% |
| raytrace.compile_peak_rss_kib | 110004 | 110168 | +0.149% |
| raytrace.run_peak_rss_kib | 24876 | 24876 | +0.000% |
| richards.instructions | 6.57436e+08 | 6.574269e+08 | -0.001% |
| richards.score | 3513 | 3449 | -1.822% |
| richards.compile_seconds | 0.278734 | 0.276245 | -0.893% |
| richards.compile_instructions | 2.679174e+09 | 2.679578e+09 | +0.015% |
| richards.wasm_bytes | 1553028 | 1553983 | +0.061% |
| richards.compile_page_faults | 18766 | 18606 | -0.853% |
| richards.compile_peak_rss_kib | 106144 | 106176 | +0.030% |
| richards.run_peak_rss_kib | 24876 | 24876 | +0.000% |
| navier-stokes.instructions | 1.603173e+09 | 1.603508e+09 | +0.021% |
| navier-stokes.score | 7471 | 7435 | -0.482% |
| navier-stokes.compile_seconds | 0.280382 | 0.278937 | -0.515% |
| navier-stokes.compile_instructions | 2.707333e+09 | 2.707779e+09 | +0.016% |
| navier-stokes.wasm_bytes | 1553676 | 1554631 | +0.061% |
| navier-stokes.compile_page_faults | 19014 | 18920 | -0.494% |
| navier-stokes.compile_peak_rss_kib | 106616 | 106076 | -0.506% |
| navier-stokes.run_peak_rss_kib | 24876 | 24876 | +0.000% |
| deltablue.instructions | 8.422817e+08 | 8.423236e+08 | +0.005% |
| deltablue.score | 3418 | 3438 | +0.585% |
| deltablue.compile_seconds | 0.287924 | 0.288622 | +0.242% |
| deltablue.compile_instructions | 2.76063e+09 | 2.760809e+09 | +0.006% |
| deltablue.wasm_bytes | 1575613 | 1576568 | +0.061% |
| deltablue.compile_page_faults | 19537 | 19617 | +0.409% |
| deltablue.compile_peak_rss_kib | 110532 | 109428 | -0.999% |
| deltablue.run_peak_rss_kib | 25548 | 25320 | -0.892% |
| splay.instructions | 6.434757e+08 | 6.434798e+08 | +0.001% |
| splay.score | 8027 | 7799 | -2.840% |
| splay.compile_seconds | 0.269365 | 0.266934 | -0.902% |
| splay.compile_instructions | 2.573446e+09 | 2.574583e+09 | +0.044% |
| splay.wasm_bytes | 1114914 | 1115869 | +0.086% |
| splay.compile_page_faults | 18425 | 18281 | -0.782% |
| splay.compile_peak_rss_kib | 105628 | 105204 | -0.401% |
| splay.run_peak_rss_kib | 262056 | 262280 | +0.085% |
| crypto.instructions | 7.730957e+08 | 7.730946e+08 | -0.000% |
| crypto.score | 3994 | 3914 | -2.003% |
| crypto.compile_seconds | 0.326403 | 0.324965 | -0.441% |
| crypto.compile_instructions | 3.122784e+09 | 3.124241e+09 | +0.047% |
| crypto.wasm_bytes | 1687157 | 1688112 | +0.057% |
| crypto.compile_page_faults | 21537 | 21571 | +0.158% |
| crypto.compile_peak_rss_kib | 116616 | 116844 | +0.196% |
| crypto.run_peak_rss_kib | 24876 | 24876 | +0.000% |

Retention and remaining work: settlement queue/waker storage is absent in an idle Store, and shared helper/global metadata is absent for private Wasm use. The per-view cache uses existing bits. Initialized metadata remains bounded by the documented 128 backing/258 accessor-slot/4,096 waiter limits. No embedding API signature changed in this follow-up. Faster cross-backing bulk copies, Memory-object cloning and peer mutable-limiter callbacks remain as previously documented; this follow-up does not add scratch buffers or another allocation representation.
