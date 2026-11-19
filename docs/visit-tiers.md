# Leaving tier 0 during a page visit

A compiler finishing on another thread does not change a running Store. The three opportunities that matter are discovering hot functions, publishing finished bodies so the next call enters native code, and linking known hot bodies before a repeat visit starts. The host controls all three. Active interpreter frames finish in tier 0.

## Why the captures repeated the work

In the five supplied React captures every reported installation had `cached:false`. TodoMVC's first batch waited about 129 ms before dispatch, spent 83 ms compiling, and waited another 185 ms for installation. Its second batch took 441 ms from opening to installation. On the second page the corresponding intervals were 404 and 464 ms. The longest observed open-to-install intervals in TodoMVC, Complex, Redux, ReduxComplex and Stockcharts were 464, 571, 570, 586 and 459 ms respectively. Stockcharts dispatched three batches with 45 functions near navigation. They never reached the old page's installer.

The old manual API already wrote the link record and native module from `TierUpRequest::compile`, including when installation later failed or was cancelled. Reuse required engine disk caching, a usable private directory, a supported namespace and a matching index. There was no in-process batch history. Index lookup started only after a new visit reached the promotion threshold. Independent units included the Store-assigned lazy base in the program and cache digests. Generated Function and eval programs were excluded from that disk path. Matching source ranges and Wasm lengths leave the namespace and canonical-name layout undetermined.

TodoMVC also logged rejection of the host's Wasm cache directory because an ancestor was untrusted or shared-writable. The captures do not expose the return from the embedder's `Host::dynamic_disk_cache`, the engine's directory lookup, or the bound namespace digest. They establish the missed reuse and the host cache warning. Identifying a particular engine disk miss requires the host policy, directory result and bound key for that visit. The model below disables disk and reproduces the missed reuse with the boundary-only scheduler. [Batch record format and prior replay measurements](tier-up-batching.md)

## For an embedder with its own compiler

The names below are in `ferroscript::embedding`. `T: embedding::Host` and the owning Store uses the same Wasmtime Engine as the workers.

1. Keep one `TierUpHistory::default()` per group of Stores permitted to share code. Clone the handle across navigations, including when creating a fresh Store. Enable dynamic compilation on the runtime, then call `enable_background_tier_up(store: &mut Store<T>, limit: usize) -> Result<()>`.
2. Before linking or scheduling guest work, call `enable_tier_up_checkpoints(store: &mut Store<T>, history: TierUpHistory, hook: impl Fn(StoreContextMut<'_, T>) -> Result<()> + Send + Sync + 'static) -> Result<TierUpWake>`. This opts into eager offers and in-turn polling on the manual queue. A Store with a managed tier-up worker pool cannot also register this hook. It requires indexed function tables (`JavascriptOptions::optimize_function_tables`, enabled in the default Browser and Script configurations). The options bit governs eligibility across runtime variants. Unoptimized and REPL configurations with the bit cleared use the original between-turn API.
3. Link the lazy unit as usual. Linking invokes the hook if the new namespace has compiled work available, before returning the entry that runs its first statement. The same point exists for independently generated Function and eval namespaces before their entry runs. In the hook, call `take_cached_tier_ups(store: &mut impl AsContextMut<Data=T>, limit: usize) -> Vec<CompiledTierUp>` and feed the returned results to `install_tier_up(store: &mut impl AsContextMut<Data=T>, result: CompiledTierUp) -> Result<bool>`. Taking all admitted offers here gives earliest publication. A host with a shorter link-time allowance can take fewer each time.
4. Drain the host's completion queue and use the same installer for each result. Take new work with `take_tier_up_requests_limited(store: &mut impl AsContextMut<Data=T>, capacity: usize) -> Result<Vec<TierUpRequest>>`. Supply the number of free worker or queue slots. More than one ticket can be outstanding and ready tickets can be installed in any order. The old unrestricted `take_tier_up_requests` remains available. The checkpoint queue offers the hottest available work first. Heat begins with the threshold crossing, adds the qualifying heat of coalesced functions and accrues another 256 on repeat crossings for a pending function. It measures heat observed up to dispatch.
5. On a worker call `request.compile(&Engine, impl FnOnce(&Engine, &[u8], bool) -> Result<Module>) -> Result<CompiledTierUp>`. The callback receives the generated Wasm and requested compilation tier. Publish the completion or error to the host queue **before** calling `wake.notify()`. The wake sets a flag for an executing interpreter. Use the existing event-loop notification to schedule a boundary drain when the page is idle. Keep each wake paired with the Store that issued the ticket. Install or cancel every result taken. The worker never borrows the Store. A host-native cache should key the exact Wasm bytes and tier, engine/target compatibility, compiler and runtime build and relevant policy with SHA-256. Keep the engine's relocatable link record paired with the result.
6. Continue calling the same drain routine at host boundaries, including the last boundary before navigation. Track tickets obtained through `request.ticket()` or `compiled.ticket()`. On a worker error or page teardown, `cancel_tier_up(store: &mut impl AsContextMut<Data=T>, ticket: TierUpTicket) -> bool` withdraws that visit's ticket. Installation returns false for a cancelled ticket or a different Store. A finished compile publishes to history on the worker even if the original Store has already gone away. Stale name validation also returns false and exposes an ordinary request for the current namespace.

The hook runs synchronously on the thread that already owns the Store. It may be reached during guest execution. Release queue and application locks before entering script, avoid holding guest memory slices, table pointers or a second mutable Store borrow across the hook, and do not run script or wait for the worker inside it. Publish the result and the wake in that order. The owner consumes the wake before the drain, so a concurrent publication can wake the next poll. A hook error propagates to the caller. Hosts using only the original manual API keep their boundary-only scheduling. [Complete single-worker example](../examples/visit_tiers.rs) · [Managed scheduler](tier0-background-tierup.md)

Previously, the manual API could already return multiple requests and accept out-of-order installs. Independent tickets could progress before earlier tickets were installed. The delay in a one-worker host with only boundary notifications combined worker capacity, draining policy and opportunities to re-enter the Store. Capacity-limited, heat-ordered drains allow another host to use all its workers without committing everything behind the first job in FIFO order.

## Checkpoints, identity and retention

The first hot crossing can dispatch immediately. While tickets remain outstanding, the interpreter tests for an owner-thread poll every 256 logical entries, including calls handled inside the dispatch loop. Pending functions also recross their finite heat counters. The checkpoint checks for undrained work, outstanding offers or an atomic ready notification before invoking the hook. On an idle Store there is no new Rust crossing, lock or atomic operation per entry. The Wasm entry test still has a measurable cost. Over 8,192 iterations at infinite threshold, the identity-call loop went from 6,449,675 to 6,515,210 user instructions. Its store-only control went from 2,779,635 to 2,787,826. That is eight extra instructions per iteration with the call and one in the control, or seven marginal instructions per call including code-layout effects.

Publishing updates the indexed body table for subsequent entries, including calls made by an already-active interpreter frame. It leaves suspended continuations and live register windows alone. A back-edge can make a function hot. A loop with no new call cannot enter its own published body until its next invocation. Neither long leaf execution nor time spent in a native turn gives a wall-clock bound on notification.

The visit identity hashes the source/configuration and descriptors of the entire original program, the capture layout, bound free names, runtime source build, compilation options, variant and engine compatibility with SHA-256. Dynamic programs add the exact parameters, body, kind and caller flags. A short existing source fingerprint can reject a lookup early. A positive match always requires the full identity. The batch identity also covers the sorted relative function IDs and compilation tier. The unit imports its new lazy namespace base and relocates body installation, external scalar proofs and template-object caches. Function objects, captured scopes and canonical-name registrations belong to the destination Store. Workers carry property strings with the batch and validate embedded canonical dependencies before publishing code. Different enclosing descriptors, a stale canonical dependency, a changed script, an evicted entry or incompatible code all take the ordinary path.

One history retains up to **128 compiled batches and 32 MiB** of accounted mappings, Wasm, link data, name vectors and index records. Insertion evicts the oldest completion until both limits hold. Cloning a Module and the immutable ScriptUnit shares code and backing data across Stores of the same Engine. Each installed batch still needs a destination instance, table entries and relocated linear data. The history bound excludes Wasmtime's ancillary metadata and the live instance references in each Store. A retained Module also keeps its originating Engine alive until eviction. Dropping a Store releases its namespace indices. Existing script-unit retirement also drops indices associated with retired namespaces. A host creating multiple independent histories multiplies the retention limit. Concurrent first-time compilations of the same content can still do duplicate work.

At namespace creation the engine offers up to 64 non-overlapping batches and 8 MiB of mapped-image and link payload, subject to available queue capacity. The byte cap applies to offers. Disk latency and the temporary cost of inspecting a candidate depend on the underlying files. The host controls how many it links at the checkpoint. To slice installation time, take one result at a time and check the host deadline between links. One link, including its initializer, runs to completion. Disk replay uses the existing private directory and eviction policy when the host permits it. Its shared limit is 512 MiB, with up to 4,096 records in a program index. Records have a 64 MiB limit and indices a 4 MiB limit. Concurrent compiler threads serialize the index update inside a process. Cross-process writers can lose an index hit. The existing `FERROSCRIPT_TIER_CACHE=0` or `FERROSCRIPT_LAZY_NATIVE_CACHE=0` override disables batch reuse. Generated Function and eval records use the same host disk policy when checkpoints are enabled. Their dynamic key and enclosing layout both participate in the code identity.

## Two visits on one worker

The model links a Browser runtime with epoch interruption enabled. Each visit uses a fresh child realm and runs the same verified application work over three synchronous turns. The driver repeats the virtual-DOM fixture three times per turn, templating twice, classes six times and Handlebars once. The expected digest for every iteration comes from a Node classic-script realm. One worker handles all native compilation. The boundary baseline drains at every boundary. The checkpoint scheduler submits one job while its worker is free, then flushes pending work at the last boundary. At navigation it cancels remaining tickets, then waits for the worker before the next visit to isolate completed first-visit work. A real host can navigate immediately. A namespace linked before publication cannot preinstall that still-running compile. The fresh-Store test reuses the Engine, immutable prepared source units and process history. The same-Store test also retains the runtime instance.

Counts below are user-mode instructions on the page thread. Full-visit totals include realm setup, linking, initialization and all three turns. They exclude runtime compilation, the worker's CPU instructions and the wait after cancelling leftover jobs. The call percentage divides tier-0 logical entries from application link through the final turn, including script initialization, by entries in an equivalent fully interpreted visit. Built-ins and the native driver are outside this denominator. Instruction shares use periodic retired-instruction samples on the exact page TID during those same turns. A stack is attributed to the innermost identifiable JS tier, including runtime helpers it invokes. A promoted module's published machine-code range also identifies generated scalar entries without a JavaScript symbol. The unknown fraction contains runtime/host frames with no identifiable JS caller as well as incomplete unwinds. Thus the reported tier-0 share is an observed lower bound. Wall times are one observation per configuration on a shared host.

| Workload | Store | Scheduler | Visit 1 · Gins / ms / calls % / T0 % / unknown % | Visit 2 · same units |
|---|---|---|---|---|
| vdom | same | boundary | 18.441 / 1353 / 68.4 / 78.3 / 11.8 | 18.506 / 1016 / 68.4 / 77.7 / 12.7 |
| vdom | same | checkpoint | 9.296 / 512 / 12.2 / 31.8 / 14.1 | 7.501 / 386 / 1.2 / 3.9 / 16.7 |
| vdom | fresh | boundary | 18.341 / 942 / 68.4 / 78.6 / 11.7 | 18.333 / 944 / 68.4 / 79.3 / 10.9 |
| vdom | fresh | checkpoint | 9.328 / 493 / 12.2 / 30.5 / 14.5 | 7.528 / 399 / 1.2 / 3.4 / 16.9 |
| templating | same | boundary | 17.377 / 870 / 67.7 / 88.4 / 1.8 | 17.491 / 882 / 67.7 / 87.4 / 2.6 |
| templating | same | checkpoint | 7.569 / 429 / 5.1 / 31.4 / 4.9 | 6.402 / 377 / 1.2 / 8.3 / 5.7 |
| templating | fresh | boundary | 17.377 / 864 / 67.7 / 88.3 / 1.8 | 17.373 / 865 / 67.7 / 88.2 / 2.3 |
| templating | fresh | checkpoint | 7.575 / 429 / 5.3 / 31.3 / 4.5 | 6.291 / 354 / 1.2 / 8.1 / 4.6 |
| classes | same | boundary | 8.845 / 464 / 73.6 / 83.3 / 3.1 | 8.991 / 464 / 73.6 / 82.0 / 4.4 |
| classes | same | checkpoint | 6.265 / 336 / 26.9 / 43.2 / 2.9 | 5.199 / 268 / 5.0 / 8.9 / 5.4 |
| classes | fresh | boundary | 8.845 / 464 / 73.6 / 83.7 / 2.7 | 8.842 / 463 / 73.6 / 83.3 / 2.9 |
| classes | fresh | checkpoint | 6.467 / 352 / 30.8 / 46.8 / 2.8 | 5.072 / 271 / 5.0 / 9.0 / 3.8 |
| handlebars | same | boundary | 9.219 / 573 / 67.0 / 78.5 / 3.0 | 8.047 / 575 / 62.9 / 64.5 / 3.2 |
| handlebars | same | checkpoint | 6.359 / 414 / 15.0 / 30.3 / 4.6 | 5.241 / 339 / 1.0 / 3.1 / 4.3 |
| handlebars | fresh | boundary | 9.219 / 561 / 67.0 / 78.0 / 3.3 | 9.160 / 554 / 67.0 / 79.4 / 2.6 |
| handlebars | fresh | checkpoint | 6.341 / 408 / 15.1 / 30.1 / 4.3 | 5.214 / 328 / 1.0 / 3.3 / 3.8 |

The following totals include all descendant compiler threads. Wall time runs through the final completion, even when the page cancelled the corresponding ticket.

| Workload | Store | Scheduler | Complete V1 · Gins / ms | Complete V2 · Gins / ms |
|---|---|---|---|---|
| vdom | same | boundary | 24.105 / 1384 | 20.230 / 1048 |
| vdom | same | checkpoint | 12.108 / 512 | 7.501 / 386 |
| vdom | fresh | boundary | 20.066 / 973 | 20.057 / 974 |
| vdom | fresh | checkpoint | 12.140 / 493 | 7.528 / 399 |
| templating | same | boundary | 18.540 / 870 | 18.654 / 882 |
| templating | same | checkpoint | 9.002 / 429 | 6.402 / 377 |
| templating | fresh | boundary | 18.540 / 864 | 18.536 / 865 |
| templating | fresh | checkpoint | 9.008 / 429 | 6.291 / 354 |
| classes | same | boundary | 10.356 / 487 | 10.501 / 484 |
| classes | same | checkpoint | 8.773 / 336 | 5.199 / 268 |
| classes | fresh | boundary | 10.356 / 485 | 10.353 / 485 |
| classes | fresh | checkpoint | 8.777 / 352 | 5.072 / 271 |
| handlebars | same | boundary | 10.050 / 573 | 8.632 / 575 |
| handlebars | same | checkpoint | 7.571 / 414 | 5.241 / 339 |
| handlebars | fresh | boundary | 10.050 / 561 | 9.990 / 555 |
| handlebars | fresh | checkpoint | 7.458 / 408 | 5.216 / 328 |

The timeline below gives milliseconds since the first visit started in a fresh Store. It shows the first successfully installed ticket and the worst completion-to-install delay across the visit. A first native sample gives an upper bound on the time of the first call. A dash means there was no scored sample in that batch. The full event ledger includes cancelled and late completions on both visits. Its `published` column covers both new code and replay. For a warm ticket, `warm_ticket_open_approx` subtracts the installer’s logged elapsed time from the host return timestamp. An early replay has no worker or dispatch interval. Turn numbers identify dispatch, publication and first native samples inside scored turns. An empty turn number places the event outside those intervals. [Per-ticket timelines](visit-tiers-batches.csv)

| Workload | Scheduler | Installed V1 | Cancelled V1 | Open | Dispatch | Worker start | Finish | Install | First native sample | Max finish → install |
|---|---|---|---|---|---|---|---|---|---|---|
| vdom | boundary | 2 | 1 | 14.1 | 403.6 | 403.7 | 492.8 | 802.8 | 803.3 | 309.9 |
| vdom | checkpoint | 17 | 0 | 15.6 | 15.8 | 15.8 | 30.4 | 30.7 | 60.2 | 2.3 |
| templating | boundary | 3 | 0 | 5.9 | 12.3 | 12.3 | 23.1 | 379.5 | — | 356.4 |
| templating | checkpoint | 7 | 0 | 6.4 | 6.6 | 6.6 | 18.5 | 18.8 | — | 35.4 |
| classes | boundary | 2 | 1 | 14.0 | 185.7 | 185.8 | 264.7 | 362.0 | 362.7 | 97.3 |
| classes | checkpoint | 15 | 0 | 13.8 | 14.0 | 14.0 | 36.2 | 36.4 | 41.4 | 3.1 |
| handlebars | boundary | 4 | 0 | 40.0 | 229.5 | 229.6 | 295.0 | 453.7 | 456.2 | 158.7 |
| handlebars | checkpoint | 9 | 0 | 39.3 | 39.5 | 39.5 | 61.3 | 61.7 | 61.9 | 6.8 |

The threshold-to-execution target depends on when the worker starts and when the function is called again. This table subtracts actual worker elapsed time from open-to-install and open-to-first-native-sample. An installation that is already late proves a miss. A late first sample on timely installed code leaves the exact first-call time unresolved.

| Workload, fresh Store | Published | Sampled V1 | Native by compile + 5 ms, witnessed | Published by compile + 5 ms | Late at publication | Median finish → install (ms) |
|---|---|---|---|---|---|---|
| vdom | 17 | 15 | 0 | 7 | 10 | 0.75 |
| templating | 7 | 6 | 0 | 2 | 5 | 0.34 |
| classes | 15 | 12 | 0 | 4 | 11 | 0.24 |
| handlebars | 9 | 9 | 3 | 3 | 6 | 0.27 |

A single occupied worker can leave other hot batches waiting through several compilations. A ready notification also has to wait for the next eligible entry or the next host boundary. The 256-entry bound is expressed in calls, so a long call or a native phase can exceed 5 ms.

A separate virtual-DOM run isolated navigation during compilation. The driver called a previously cold one-line function 10,002 times only at the end of turn three. Its ticket opened at 1,336.593 ms, dispatched at 1,336.704 and was cancelled at 1,336.736. The worker started at 1,336.741 and finished at 1,345.413, after the first visit had lost installation rights. Visit two began at 1,347.560 in a fresh Store. Its 1.474 ms initial link published all 18 batches, including the late one, before entry. The second visit made zero compiler calls.

### The threshold's own cost

These are first-visit interpreter entries with **synchronous** promotion divided by the equivalent all-interpreted call count. Synchronous promotion removes scheduler and worker delay. Back-edge heat also advances counters, so a function may leave before making that many calls.

| Workload | Eligible calls in all-interpreted control | At 1,000 (%) | At 10,000 (%) |
|---|---|---|---|
| vdom | 3,415,298 | 0.9 | 7.2 |
| templating | 5,277,195 | 0.4 | 2.5 |
| classes | 2,661,177 | 3.4 | 19.8 |
| handlebars | 1,946,391 | 1.8 | 10.0 |

### Second-visit startup and memory

Link columns include the ordinary independent-unit link, index lookup, validation and all offers installed synchronously during that link. The linear-memory figures are allocator page growth and include ordinary script data. Table growth is in Wasm code slots. The installed-data column sums the relocatable data payloads of every successful visit-two installation, including generated functions. Later dynamic namespace links are included in visit totals and in the replay/compile counts. History usage is captured at the end of the main unit link. Realms reuse the native mappings. Allocator page growth can be zero when a Store already has space.

| Workload | Store | Cold link ins / ms | Warm link ins / ms | History bytes / batches | Linear growth V1 / V2, bytes | Table growth V1 / V2, slots | V2 installed data, B | V2 replayed | V2 compiled |
|---|---|---|---|---|---|---|---|---|---|
| vdom | same | 282,474 / 0.11 | 4,091,788 / 1.39 | 1,086,860 / 17 | 131,072 / 65,536 | 0 / 36 | 8,504 | 17 | 0 |
| vdom | fresh | 282,872 / 0.09 | 4,629,001 / 1.34 | 1,086,860 / 17 | 131,072 / 196,608 | 0 / 36 | 8,504 | 17 | 0 |
| templating | same | 237,107 / 0.08 | 1,858,873 / 0.63 | 462,317 / 7 | 131,072 / 0 | 0 / 12 | 4,832 | 7 | 0 |
| templating | fresh | 240,746 / 0.08 | 2,169,807 / 0.67 | 462,317 / 7 | 131,072 / 196,608 | 0 / 12 | 4,832 | 7 | 0 |
| classes | same | 365,977 / 0.10 | 4,004,894 / 1.33 | 1,005,623 / 19 | 131,072 / 65,536 | 0 / 50 | 6,140 | 19 | 0 |
| classes | fresh | 365,954 / 0.10 | 4,149,999 / 1.20 | 901,007 / 15 | 131,072 / 196,608 | 0 / 51 | 6,208 | 15 | 0 |
| handlebars | same | 540,527 / 0.12 | 2,137,639 / 0.73 | 502,360 / 10 | 196,608 / 131,072 | 0 / 18 | 2,736 | 7 | 0 |
| handlebars | fresh | 543,870 / 0.12 | 2,167,898 / 0.67 | 470,885 / 9 | 196,608 / 262,144 | 0 / 17 | 4,304 | 9 | 0 |

For a cold miss, the model also linked an unseen version of each page in fresh Stores with checkpoints off and on. Each pair used the same lazy shell, alternated order and performed no compilation. The table gives the median of six paired differences with disk disabled.

| Different page, populated history | Plain link instructions | Paired instruction delta | Delta (%) | Paired time delta (µs) |
|---|---|---|---|---|
| vdom | 276,374 | +300 | +0.11 | -0.9 |
| handlebars | 532,284 | +537 | +0.10 | -0.0 |

A separate run used an initially empty private directory and discarded the entire process history between visits. The second Store had to read the index and map the native artifacts from disk.

| Private disk directory | Cold link ins / ms | Warm disk link ins / ms | V2 replayed | V2 compiled |
|---|---|---|---|---|
| vdom | 538,567 / 0.14 | 9,517,087 / 2.61 | 16 | 0 |
| handlebars | 1,094,267 / 0.26 | 4,105,802 / 1.51 | 10 | 0 |

On the same candidate runtime, enabling the hook below the 10,000 threshold changed the paired median by +0.00 page instructions per identity call across six 1,024-call turns. Neither configuration dispatched a job. This comparison isolates opting in. The earlier seven-instruction figure compares the candidate runtime to the previous runtime binary.

### Remaining tier-0 work

| Workload | Store | V2 / checkpoint V1 fraction (%) | V2 / boundary V1 fraction (%) | V2 / checkpoint V1 estimated tier-0 instructions (%) |
|---|---|---|---|---|
| vdom | same | 12.3 | 5.0 | 9.9 |
| vdom | fresh | 11.2 | 4.3 | 9.0 |
| templating | same | 26.4 | 9.4 | 22.3 |
| templating | fresh | 25.8 | 9.2 | 21.6 |
| classes | same | 20.7 | 10.7 | 17.1 |
| classes | fresh | 19.2 | 10.7 | 15.0 |
| handlebars | same | 10.3 | 4.0 | 8.6 |
| handlebars | fresh | 11.1 | 4.3 | 9.2 |

All eight checkpoint configurations made zero calls to the native compiler on visit two. In a fresh Store the four workloads replayed all 17, 7, 15 and 9 completed batches respectively. The independent script's ready batches were installed during link. Handlebars also constructs functions during execution, so those records became eligible before the corresponding generated entry ran. In the same Store, Handlebars issued seven replay installations for ten first-visit records. The existing dynamic-unit reuse path can return a previously linked unit in that Store. There was no second-visit compilation.

Against the checkpoint scheduler's own first visit, virtual-DOM and Handlebars met the 15% tier-0-share target under both Store policies. Templating and classes missed it. In the fresh Store they retained 25.8% and 19.2% respectively of their first-visit tier-0 fraction. All four were below 11% of the **boundary-only** first-visit fraction. The estimated instruction column multiplies each visit's sampled fraction by its scored page-thread PMU count. Unknown samples remain unallocated.

Early replay preserves evidence of a finished compile. It leaves functions that stayed below the first visit's threshold in tier 0. The two misses still had approximately 1.2% and 5.0% of eligible calls interpreted. To cover those functions would require additional evidence, such as execution-cost sampling for low-call-count functions, or admitting more first-visit work at a lower threshold. The synchronous threshold table gives the attainable change in first-visit call share before accounting for that extra compiler work.

To estimate the opportunity for replacing active frames, a separate same-Store run sampled page user instructions every 12,000,019 instructions with DWARF stacks and the tagged interpreter source catalog. The counts below are samples. The narrow column requires a function with a loop and no explicit call in its body. The broader column admits a call elsewhere in that function. Both characterize functions, so neither measures exact time inside a particular loop. Accessors can also call script implicitly. A post-install sample identifies an interpreter frame of a matched main-source function after its batch was published. Generated-source samples and source ranges that could not be matched are excluded from the last four columns.

| Workload | Visit | Tier-0 / all samples | Main-source mapped | Loop and no explicit calls in function | Contains a call-free loop | Active after own installation |
|---|---|---|---|---|---|---|
| vdom | 1 | 239 / 792 | 239 | 0 | 8 | 0 |
| vdom | 2 | 30 / 627 | 30 | 0 | 0 | — |
| templating | 1 | 210 / 622 | 210 | 0 | 24 | 0 |
| templating | 2 | 40 / 523 | 40 | 0 | 0 | — |
| classes | 1 | 230 / 520 | 210 | 7 | 71 | 11 |
| classes | 2 | 27 / 427 | 24 | 0 | 0 | — |
| handlebars | 1 | 156 / 529 | 93 | 0 | 0 | 0 |
| handlebars | 2 | 15 / 436 | 14 | 0 | 0 | — |

The most frequently sampled remaining tier-0 source locations on visit two were vdom removeChild@2327 (6), initialState@14203 (5). templating mustache@6499 (9), format@3156 (8). classes update@7280 (4), toJSON@8819 (3). handlebars d@6726 (3), d@14262 (2). Counts in parentheses are samples in this separate run.

## Reproducing the measurements

Generate inputs with `python3 bench/tier0/visit-inputs.py target/visit-tiers/inputs --handlebars /data/ferro-agents/shared-bench/handlebars`. Build the example with `scripts/agent-cargo.sh build --example visit_tiers`. The example accepts `SOURCE DRIVER boundary|checkpoint|sync same|fresh THRESHOLD`. Use `FERROSCRIPT_EVAL_TIER_THRESHOLD` equal to the page threshold so functions created by Handlebars have the same policy. Enable `FERROSCRIPT_TIER_STATS=1` for timestamps, and `FERROSCRIPT_PERF_MAP=1` for Wasm names. The engine and driver are compiled before the first visit starts.

For instruction shares, record `perf record -e instructions:u -c 4000019 --clockid mono --call-graph fp` around the example, save its stdout separately, and feed `perf script -F comm,tid,time,ip,sym --ns` to `python3 bench/tier0/visit-samples.py RUN.csv`. The ledger's timestamps are milliseconds since the example's monotonic origin, common to the page and worker threads. For the source-level loop estimate, record DWARF stacks with a tier-0 catalog and use `bench/tier0/visit-loops.py`.

## Correctness and landing checks

The JS regressions passed 914/914, the library suite passed 719 with 42 ignored, and the CLI suite passed 29/29. Both linked interpreter corpus runs passed 1,828 cases with the encoder cross-check. Threshold 2 recorded 132,702 interpreter entries and 9,810 compilations. Infinite threshold recorded 26,819,825 entries and zero compilations. The protected-path check passed. The regressions exercise captured cells, strict receivers, template object identity within and across namespaces, cancellation before compile, unchanged source in another Store, recovery from disk with an empty history and eviction across 2,048 distinct insertions.

The six-Zoo gate against `main-8f43c6a2-ferroscript` passed 54/54. Each Zoo image was byte-identical to its reference. After the final manual-cache changes, the rebuilt CLI reproduced the gate candidate’s SHA-256 for all six images. The example build overlapped 39 seconds of the gate. The recorded workload matrix began after the gate exited. The original JS and library runs preceded the final manual-cache refinements. For the new mid-turn regression, the filter was placed before the wrapper's test-argument separator, which ran the full library suite a second time with diagnostic logging enabled. All 720 passed, with 42 ignored. The new regression observes installation with an active interpreter frame within 256 entries into an unrelated infinite-threshold callee. The final model includes both in-memory and disk-only replay, including generated Handlebars functions.

| Zoo workload | Fixed-run instructions Δ | Score Δ | Compile CPU Δ | Wasm bytes |
|---|---:|---:|---:|---:|
| raytrace | -0.001% | -0.40% | -2.77% | 1,605,881 |
| richards | +0.000% | +0.97% | +4.39% | 1,569,572 |
| navier-stokes | -0.002% | +0.00% | +3.87% | 1,570,113 |
| deltablue | -0.002% | +0.18% | +2.68% | 1,592,079 |
| splay | +0.004% | -0.98% | -4.20% | 1,131,286 |
| crypto | +0.000% | -1.80% | +5.29% | 1,702,784 |
