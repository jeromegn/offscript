# Page-realm loops and calls

Under manual background promotion, a Browser page spends the entire first benchmark turn in tier 0. Lowering the heat threshold from 10,000 to 1,000 makes the request earlier. The first opportunity to dispatch it is still the checkpoint after the seven samples. Both the empty-loop function and the identity function are demonstrably interpreted. With the changes here, the empty row falls from 316 to 287 retired user instructions per iteration and the call row from 1,593 to 1,054. Existing embedders get both changes on upgrade.

The follow-up measured global bindings across 33 classic-script workloads and repeated these controls after optimizing linked page reads and writes. See [Global bindings in classic page scripts](global-bindings.md).

## Reproduction

The reference engine is fcc418b8. The Bowser page on e7cb8abd has a timer turn per **row**. Adaptive warm-up and seven timed calls to the same row function all occur before that timer returns. There is no checkpoint between samples. Its `sink` and `trivial` are script globals, while the row function has a register-local loop index and parameter. The measured call row includes resolving the assignment target, finding `trivial`, passing `i` and writing the result. The 17.17 and 91.56 ns minima differ by 74.39 ns. The reported 77 ns is the median difference, 95.90 − 19.33 = 76.57 ns. The page's instruction CSV uses batches of at most 256. Its default-tier 438 / 2,103 and forced-interpreter 416 / 2,018 instructions per iteration include different amounts of fixed probe work from the long wall-time batches.

`examples/page_tiers.rs` instantiates the real runtime with `runtime_config()`, links inert Browser imports, starts the runtime and calls `page_init`. For the child it creates realm 7, enters through the child's Object function and verifies the active realm ID. It compiles the row as a lazy linked script with one-function batching, or as an eager native script. A prelinked driver invokes the same JS function for each batch. Drivers follow the page's 128 → fourfold → 1,000,000 warm-up, stopping at 12 ms. The probe withholds manual drain/install through the last sample. Separate driver entries let Rust read the current guest thread's PMU counter and `fs_tier0_entries` around each batch. Rust driver entry/exit is inside the timing, setup, counter inspection and output are outside. Worker instructions are excluded. Every cell uses a fresh Store and validates the last sink value. The reproduction runs the controls without the embedder’s DOM or JavaScript adapter.

Two processes per cell, reversed binary order in the second pass, seven samples per process on CPU 14 of a Ryzen 9 7950X. Managed workers used CPU 12. Tables give minimum ns (as in the handoff) and median instructions divided by actual batch size. The shared host was busy. For example the reference child interpreter call minimum/median was 76.1/79.4 ns, while the manual 10,000 call was 77.8/104.9 with identical instructions. Wall deltas of a few percent have limited resolution. Independent CPU 8 baseline runs also gave 316 / 1,593 instructions. The engine-only reproduction establishes tier and magnitude. The original browser process did not record its tiers, and the original 91.6 ns was not exactly reproduced.

Build with `scripts/agent-cargo.sh build --example page_tiers`. Run the binary for `child`, `first` or `script`. For example, `timeout 180 taskset -c 14 target/test262/examples/page_tiers child bg10000`. Output columns are realm, mode, row, phase, iterations, elapsed ns, page-thread instructions and incremental interpreted entries. Diagnostics on stderr include compiled sizes, compile/install times and ticket counts. For the reference, use the standalone probe from e63cf357 with the engine sources at fcc418b8. This worktree retains paired raw samples in `target/page-tiers/{baseline,final}-{child,first,script}-{1,2}.csv`, the traced instructions in `trace-{inf,native}.txt` there, and the checkpoint source and patch in `target/page-tiers/experiment/`. The mode sets the threshold explicitly. The embedding API itself leaves promotion policy to the host. The manual request limit is 64 pending batches, separate from the 10,000 heat threshold.

**Replay of the page driver.** A second probe loaded the supplied HTML script, retained its full case array and executed its own `next()`, `time(row,n)`, adaptive warm-up and seven samples in a single guest entry per row. Setup supplied inert DOM objects and event constructors. Rust explicitly invoked the two scheduled turns, removed the URL filter, bracketed each clock read with a host counter marker and used `Date.now()` for the adaptive decision. Manual threshold was 10,000, installing ready code after setup and after the empty turn. Across two processes the empty row used one million iterations and the call row 524,288. Minimum/median ns were **18.47/19.10 → 13.37/13.49** and **74.69/76.97 → 45.80/46.21** respectively. Each timed empty sample added one tier-0 entry and each timed call sample 524,289, even after the first row's checkpoint. Retired instructions matched the small probe to rounding in both binaries. This checks the inference about a real guest timer entry independently of the Rust-driven sample loop.

## Child Browser realm

Each timing pair is reference → changed, in ns. The instruction columns use the same order. The marginal call columns subtract the empty control, so they include both global operations. Differences between independent timing minima are estimates.

| Policy and phase | Empty ns | Call row ns | Marginal ns | Empty instructions | Call row instructions | Marginal instructions |
|---|---:|---:|---:|---:|---:|---:|
| Interpreter only | 17.68 → 12.23 | 76.12 → 45.64 | 58.44 → 33.41 | 316 → 287 | 1,593 → 1,054 | 1,277 → 767 |
| Manual 10,000, first turn | 17.37 → 12.81 | 77.79 → 45.84 | 60.42 → 33.03 | 316 → 287 | 1,593 → 1,054 | 1,277 → 767 |
| Manual 1,000, first turn | 17.59 → 12.97 | 77.16 → 46.47 | 59.57 → 33.50 | 316 → 287 | 1,593 → 1,054 | 1,277 → 767 |
| Manual 10,000, after installation | 2.43 → 2.43 | 13.54 → 13.47 | 11.11 → 11.04 | 28 → 28 | 339 → 339 | 311 → 311 |
| Manual 1,000, after installation | 2.42 → 2.44 | 13.99 → 13.51 | 11.57 → 11.07 | 28 → 28 | 339 → 339 | 311 → 311 |
| Synchronous 10,000, warm | 2.41 → 2.42 | 16.23 → 16.16 | 13.82 → 13.74 | 28 → 28 | 400 → 400 | 372 → 372 |
| Eager native | 2.41 → 2.41 | 15.26 → 15.03 | 12.85 → 12.62 | 28 → 28 | 385 → 385 | 357 → 357 |
| Managed workers 10,000, warm | 2.42 → 2.44 | 16.45 → 15.95 | 14.03 → 13.51 | 28 → 28 | 400 → 400 | 372 → 372 |

With a matching `sink = i` control the interpreter-only incremental cost of calling is **920 → 406 instructions**, or 43.1 → 17.9 ns by the minima. Comparable native call-minus-store costs are 66 instructions for the coalesced manual install, 127 for synchronous promotion and 112 for eager native. All three native store controls retire 273 instructions. Module boundaries, guarded targets and what the native compiler can inline differ between compilation policies.

**Tier transitions.** With threshold infinity each empty sample adds one interpreted entry, each call sample N+1. Entries count logical calls handled by tier 0, including the new leaf shortcut inside its caller. Manual scheduling gives the same counts at both thresholds. Its first checkpoint compiles on a worker and joins for this experiment, guaranteeing that the measured next turn uses the install. A nonblocking host can spend additional turns waiting. After the install both rows add zero interpreted entries. With synchronous promotion the first call row warm-ups at 128, 512 and 2,048 add 129, 513 and 2,049 entries. The 8,192 batch adds 7,312. Its active loop finishes interpreted, while later calls within it run the newly native identity. The following row entry promotes the loop and adds zero. The empty loop counts back-edges towards heat and promotes on its next entry. Eager native starts with zero and stays there.

Managed scheduling can switch the identity at a call boundary inside a batch and the loop on a later invocation within the *same timer turn*. One changed run still had 44,432 interpreted entries in its first 131,072-iteration timed call batch. Later samples had zero. In the empty row a mid-turn count of zero is compatible with installation before the next interpreter window opens. The profiling field counts installations with a live register window. Finishing the workers at the end of the experiment guarantees settlement.

## Where a call goes

The following counts come from single-stepping a live, warmed **reference** child-realm call. A parent tracer broke at consecutive `fs_tier0_loop` callee entries, identified Wasmtime code by the process perf map, and matched instruction offsets to the cached Browser runtime ELF. Timing used an ordinary untraced process. The trace covers 1,587 instructions in one small-index iteration. The inclusive PMU mean over a large batch is 1,593, including occasional allocation/GC work and loop exit. Boundaries below follow the executed handler from immediately after dispatch of Call to the caller's next dispatch. Each instruction appears once.

| Interpreter work | Instructions |
|---|---:|
| Publish caller PC, load/check target, Function cast, table/trampoline and directory availability | 58 |
| Realm count and same-realm strict/tag comparison | 9 |
| Function protocol bit and positive call budget | 7 |
| Descriptor, ID, directory slot and record flag checks | 24 |
| Heat/threshold guard on an infinity or pending header | 8 |
| Allocate the one-element JSArgs, copy the argument and perform the barrier | 98 |
| Load and normalize receiver, including 35 inside the receiver helper | 54 |
| Push register window and record source/stack position, including 50 in push | 62 |
| Save/set call globals, decrement budget, increment entry counter and prepare init | 76 |
| Initialize scope and parameters, including formal copy into the window | 73 |
| Marshal the recursive dispatch call | 24 |
| Callee loop prologue, dispatch, Load, dispatch, Return and epilogue | 121 |
| Caller cleanup, window pop/clear (22), restore globals and resume dispatch | 120 |
| **Call handler including its callee** | **734** |

The 73 instructions reuse the closure scope. This identity allocates no lexical Scope. The realm path consists of four count-test instructions plus five further instructions once another realm exists. It performs no switch, context save, host crossing or per-realm lookup. Budget check alone takes four instructions, threshold test takes eight, and decrement/restoration are inside the protocol rows. Bounded heat and feedback recording during warm-up cost extra until the header is queued.

Of the 1,277 extra instructions relative to the empty loop, the store control accounts for 357, and the call/return path above accounts for 734. The residual is about 186 for extra caller bytecodes, target lookup, staging and the difference between the single trace and the batch average. The trace includes 68 instructions in the cached global read helper. Scope resolution and the persistent global assignment remain substantial even after optimizing the callee.

A second single-step trace on eager native recorded **385 instructions** from one `fs_global_cached_write` entry to the next. Of these, 162 were in the assignment helpers (77 cached write, 57 assignment, 28 binding write), 33 in global binding resolution, 54 in global get, 28 in the direct-target guard, 31 in number boxing and 77 in the compiled caller. On this successful guarded path the identity's native body has no separate executed entry. Its returned value flows through the caller. Published bodies in separate compilation batches can take a different path, as the per-policy PMU results show.

## Changes and scope

* The emitter recognizes a discarded increment or decrement of an ordinary register local before emitting the three original opcodes. The replacement occupies three bytecode bytes in place of seven. The handler calls the existing numeric update, retains its result in the accumulator and writes the register only after successful coercion. BigInt, object coercion, exceptions, checked lexical storage, properties and uses of a postfix result retain their semantics.
* The call opcodes share argument-vector construction. Zero arguments can use the existing empty vector, one and two arguments initialize the exact final array directly, and larger calls copy evaluated register values in order. This preserves independent argument vectors when values can escape, including direct eval, tail and constructor paths.
* After checking the actual closure, realm, protocol, remaining budget and heat, the interpreter can execute an initial `Load register; Return` in the caller. The record must have only ordinary register initialization (an arrow flag is allowed), and the whole window must fit **already allocated** register capacity. Otherwise normal push/overflow handling runs. The receiver still undergoes normal conversion. Parameter values come from evaluated actuals. A missing parameter or uninitialized local yields undefined. There is no intervening call, allocation or throw inside the two bytecodes, so no observable callee activation needs installing for them. The entry counter still advances. Scope initialization, constructors, checked reads, non-simple parameters, suspension, cleanup, changed targets, cross-realm and hot transitions all have their general paths. No cached assumption about the identity of the global function is involved.

In an intermediate build with the vector and update changes only, the child retired 281 / 1,541 instructions per iteration. Keeping the real argument vector, push and pop while skipping callee dispatch measured about 277 / 1,187. The final 287 / 1,054 includes changes to register allocation and code layout in the shared interpreter. A smaller source-level path need not reduce unrelated dispatch instructions. The general call benefits most at low arity, and the register-return shortcut applies to a narrow class of tiny functions. There is no whole-page speedup estimate for cached DOM reads or event dispatch from these controls.

The 36-byte function header, register-window layout, and suspended-frame representation stay the same. There is no per-function flag, cache, root, new host crossing or retained argument buffer. Unused local updates shrink bytecode. On the Browser runtime the portable runtime grew 2,125,312 → 2,125,440 bytes, native text 10,125,312 → 10,129,408, and serialized native artifact 14,818,608 → 14,827,064. In both Browser and Script ELF prologues, the dispatch frame reserves 1,168 bytes on the machine stack, down from 1,200. These are code, image and frame sizes. They do not measure RSS. On an eligible identity call the shortcut avoids the 24-byte one-argument JSArgs bump allocation seen in the trace (16-byte header, four-byte reference, alignment), initializing a window and recursively entering the dispatch function.

### Prior experiments

`docs/tier0-fast-paths.md` and `docs/tier0-direct-calls.md` describe the numeric fast paths and direct interpreted entry already in main. The older 1,165 → 955-instruction differential used local bindings and a different engine. Saving callers in the GC register table was slower. Removing the dispatch clamp saved instructions but increased branch misses and cycles. Neither is part of this change.

* `agent/interp-calls` (`a687bd7da:docs/interp-call-path.md`) tried register-to-register argument transfer on ordinary exact-arity calls. It retained recursive dispatch, missed its functional workload cycle target, slowed the warm page and failed two optimized overflow/cleanup cases at infinity.
* `agent/inline-calls` (`4e9c73ac6:docs/inline-calls.md`) copied native callees for guarded inlining and lost observable JS stack frames and call-site locations.
* `agent/unboxed-calls` (`18fad896b:docs/unboxed-calls.md`) added guarded numeric entries. Materializing values at later boundaries and losing coverage at nested direct calls outweighed its kernel benefit.
* `agent/call-study` (`a52101b73:docs/call-study.md`) found modest gains from table initialization changes. Typed entries lost on whole workloads and failed source-stack checks. Outlining cold interpreter handlers improved some applications but increased the frame by 144 bytes and runtime text by about 28 KiB, with unresolved exceptional writeback.

There is no evidence that a new engine revision makes those general strategies profitable. On this workload, during a single manual-checkpoint turn, a known, nonthrowing pair of bytecodes executes hundreds of thousands of times. This permits removing the activation itself without rewriting general call transfer or native stack metadata.

## Realm comparison

The same source, compile options, driver, sink check and scheduler give the following empty / call-row minima in ns. PMU medians are rounded to whole instructions. The Browser first-realm test creates no child.

| Policy | Browser first, before → after | Browser child, before → after | Script first, before → after |
|---|---:|---:|---:|
| Interpreter | 18.41 / 75.04 → 13.16 / 46.02 | 17.68 / 76.12 → 12.23 / 45.64 | 17.67 / 76.11 → 13.83 / 49.64 |
| Manual 10,000 | 18.71 / 75.27 → 13.14 / 45.89 | 17.37 / 77.79 → 12.81 / 45.84 | 18.60 / 76.02 → 14.19 / 50.28 |
| Manual 1,000 | 18.61 / 75.68 → 12.72 / 46.60 | 17.59 / 77.16 → 12.97 / 46.47 | 18.19 / 76.02 → 13.81 / 49.26 |
| Synchronous | 2.44 / 16.41 → 2.44 / 16.16 | 2.41 / 16.23 → 2.42 / 16.16 | 2.45 / 16.14 → 2.43 / 16.42 |
| Eager native | 2.42 / 15.16 → 2.44 / 15.29 | 2.41 / 15.26 → 2.41 / 15.03 | 2.45 / 15.12 → 2.44 / 15.18 |
| Managed workers | 2.43 / 16.26 → 2.45 / 16.17 | 2.42 / 16.45 → 2.44 / 15.95 | 2.44 / 16.10 → 2.44 / 16.02 |

Both first realms retire 316 / about 1,585 originally and 287 / 1,049 after, for each interpreted policy. The child's call row costs about eight extra instructions originally and five after. The extra tag check accounts for five in the trace. These medians also include allocation/collector work. The call-free interpreted loop shows no extra realm instructions. Synchronous and managed warm native rows retire 28 / 400, eager native 28 / 385, in all three realm configurations. Extra Browser globals have no measurable instruction penalty on these rows.

## Leaving tier 0 during a turn

**Existing API.** The chosen interpreter changes require no embedder changes. A host willing to publish code while a script is running can already opt in during Store setup, after `enable_dynamic` and before running page scripts.

```rust
embedding::enable_background_tier_up_workers(
    &mut store, 64, 2, false, compile_native_on_worker,
)?;
```

The callback receives `(&Engine, &[u8], bool)` and returns a Module for that Engine. Honor the requested native compilation level. The worker pool and result queue are bounded. Pending entries retry the existing hot-entry crossing every 256 entries. Managed installation there made both timed rows native in this probe. Call `embedding::poll_tier_up(&mut store)?` at additional host safe points for a nonblocking poll, or `finish_tier_up` at a boundary where waiting is appropriate.

Hosts keeping their own scheduler can continue calling `enable_background_tier_up(&mut store, limit)`, draining `take_tier_up_requests`, compiling off-Store, then calling `install_tier_up` or `cancel_tier_up` on the owning thread. Mid-turn publication requires a point on that thread with a live Wasmtime Caller, a result ready from a prior dispatch, indexed function tables and permission from the host to link code there. If the host both dispatches and installs only between turns, polling during the first turn cannot discover compiled code requested during that turn. The managed scheduler covers both operations. Cross-thread use of the Store or outstanding borrows into memory/tables across installation would violate the embedding contract. Installation can grow memory, allocate/GC, run the link entry and publish slots while outer frames or JS continuations are live. Use current views after the callback and preserve strict mode, realm ownership, ticket validation and exception unwinding. Unindexed runtimes enforce between-turn installation.

**Back-edge experiment.** A disposable Browser runtime counted down from 4,096 on taken interpreted back-edges, crossing a host import on zero. A prior turn had heated the same loop and identity and a worker result was already available. The page-thread callback could take that result and call `install_tier_up(&mut caller, batch)`. Four fresh Stores per row, one million iterations per timed turn, with compilation excluded. The two-register driver accepts a starting index to permit an explicit handoff. The initial poll after arming occurred after 4,095 identity calls. In the install cases the profile confirmed a publication with the loop window live.

| Probe | Empty instructions / iteration | Call row instructions / iteration | Interpreted entries, empty / call |
|---|---:|---:|---:|
| No poll, withhold batch | 287 | 1,054 | 1 / 1,000,001 |
| Poll every 4,096, withhold batch | 298 | 1,063 | 1 / 1,000,001 |
| Poll and install | 303 | 1,131 | 1 / 4,096 |
| Install and explicitly re-enter loop at index 8,192 | 121 | 403 | 1 / 4,096 |
| Install and tail-transfer from the Wasm back-edge at its first poll | 94 | 367 | 1 / 4,096 |

In the poll-and-install experiment the empty activation continued interpreting after publication. For the call row, all subsequent invocations of the identity healed to native while the active caller remained interpreted. **That mixed-tier call cost more instructions than the new register-return path.** A poll costs on idle loops too. Changed interpreter code layout contributes to the differences between these whole-run measurements. Explicitly transferring the loop index to the installed function did accelerate both rows, even with a JS transfer-condition check still in the native loop. This fixture is a bounded progress-transfer experiment. It only represents a loop whose complete live state is its counters and globals. The final row actually transfers from inside `fs_tier0_loop`. On the first successful installation, the diagnostic reads live registers 0 and 1 (next index and bound), clears a one-shot flag and uses a Wasm tail call through the healed function's normal entry. The old dispatch loop frame leaves the machine stack. Its enclosing register-window owner still cleans up on return. There is no per-iteration JS transfer guard in this version. It took **5.45 ns / 94 instructions** for empty and **15.15 ns / 367 instructions** for the call row per iteration, including install. A third loop verified every index against a separate sequence counter and the final count. All four fresh Stores for each loop passed. These native suffixes accept two live arguments, which differs from the unmodified eager one-parameter row. The experiment hard-codes a proven register layout and a ready result. General OSR needs a bytecode-PC-to-native-resume mapping, live registers/accumulator, environments, arguments/receiver, exception/cleanup sites, source stacks, budget and GC roots. Replaying a function from its beginning would repeat effects.

**Cost to amortize.** For manual 10,000 on the changed child, a warm compiler frontend plus native compile and worker handoff took 7.8–17.5 ms for the empty row and 9.7–10.6 ms for the coalesced loop and identity. Store-thread install took 0.12–0.32 ms and 0.12–0.16 ms respectively. A 128-iteration call warm-up took about 58 µs including cold entry bookkeeping in one run. Foreground compilation would dominate short turns. At the best steady rates, saving about 10 ns per empty iteration or 32 ns per call-row iteration would repay 8–10 ms of compilation in roughly 800,000 empty iterations or 310,000 calls. Background compilation can overlap the guest. The crossover for latency depends on when the result becomes usable.

The empty install had 2,765 Wasm bytes, 8,192 bytes of mapped native text in a 21,800-byte module image. The combined call install had 4,267 Wasm bytes, 12,288 text bytes in a 27,328-byte image. Text is included in the image. The existing linker can grow guest linear memory by at least a 64 KiB page to place a new unit. The Store also owns published code/table slots, with its usual script-unit lifetime and retirement rules. These sizes do not establish resident memory savings. Lowering the threshold offers no steady first-turn benefit for a boundary-only host and can admit more short-lived functions to the compile queue.

The measured headroom on the changed, manually scheduled page is about 10 ns per empty iteration and 32 ns per call-row iteration until both caller and callee can enter native code. Managed entry-boundary installation captures that opportunity when a turn contains repeated invocations. General OSR is primarily relevant to one long, already active invocation. The shim's call mix, property lookups and dispatch operations need their own measurement before assigning either saving to event delivery.

## Correctness and performance checks

The JavaScript regression target passed 905 cases, the library passed 700 tests (33 ignored), and the CLI passed 29. The full interpreter corpus with encode checking exercised both optimized and unoptimized JS output. At threshold 2 it passed 1,810 cases, with 132,358 interpreted entries and 9,658 compilations. At infinity it passed 1,810 cases, with 26,807,695 interpreted entries and zero compilations. This includes the stack-overflow and cleanup cases that blocked the earlier call-transfer experiment. The new regression covers the second parameter, a missing actual, an uninitialized local, extra arguments, object identity, escaping arguments objects, BigInt and observable or throwing numeric conversion.

An additional interpreter-only CLI comparison ran the repository's functional, virtual DOM and class workloads. Each process ran setup followed by nine checked iterations. Subtracting a setup-only process removes most startup work. Across six paired repetitions on CPU 9, with alternating binary order, median user instructions per iteration changed by −0.24%, −0.45% and −0.36%, respectively. Median cycles changed by −0.63%, −0.94% and −2.91%. All output digests matched. An earlier three-iteration, two-warm-pair sample on CPU 14 gave consistent instruction deltas but a +21% functional cycle delta. That cycle result did not persist in the longer repeat. These application results place the large identity-loop gain in context.

The performance gate against the supplied main-fcc418b8 executable used 5% score, 15% compile and 2% size limits. All seven Wasm files matched the reference byte for byte. Fixed-work instruction changes across the six Zoo rows ranged from −0.0018% to +0.0119%. The gate exited 1 solely on Splay's best score, 5,664 → 5,237 (−7.5%). Splay instructions were 664,360,868 → 664,363,055 (+0.00033%). This is the specified identical-code wall-score noise case. The full receipt is in `target/page-tiers/gate.json`.
