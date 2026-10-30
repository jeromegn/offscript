# SharedArrayBuffer, Atomics and agents

Status: implemented for Wasmtime hosts (CLI `run`, linked or whole, and the
Test262 executor, agents included); the browser host is a design below.
Lane: atomics. Code: `src/shared_memory.rs` (host side and the accessor
module), the shared-memory block at the end of `vendor/jawsm/src/wasm.rs`
(runtime side), `src/test262_agents.rs` (`$262.agent`).

## Requirements

- ECMAScript: SharedArrayBuffer (fixed and growable), typed arrays and
  DataViews over it, and `Atomics` (load, store, add, sub, and, or, xor,
  exchange, compareExchange, isLockFree, pause, wait, waitAsync, notify) on
  every integer typed-array kind, BigInt64 and BigUint64 included. The
  memory model needs real concurrency: agents are threads that share the
  data blocks.
- [[CanBlock]]: `Atomics.wait` throws a TypeError in an agent that cannot
  block (a browser's main thread). The CLI and Test262's main agent can
  block, except in tests flagged `CanBlockIsFalse`.
- Test262's `$262.agent` (start, broadcast, getReport, sleep,
  monotonicNow; in agents receiveBroadcast, report, leaving, sleep,
  monotonicNow).
- Browser: agents are Web Workers; SharedArrayBuffers are shared memories
  posted between them.
- Programs that never create a SharedArrayBuffer pay nothing: no shared
  memory, no extra module, no new imports, and no check on the paths of
  ordinary typed arrays.

## Platform check

Wasm GC objects cannot be shared between threads, and a Wasmtime `Store`
is single-threaded, so shared data must live in a shared linear memory
(the threads proposal). The vendored Wasmtime 50 supports that next to the
feature set Ferroscript enables (GC, function references, exceptions,
multi-memory), with two switches:

- the `threads` cargo feature (compiles in `SharedMemory`, its
  `atomic_wait32/64`/`atomic_notify` and the wait/notify libcalls; it was
  off), and
- `Config::shared_memory(true)`, which only gates `SharedMemory::new`; it
  does not change generated code.

The `threads` feature is not free by itself. It makes Wasmtime's
`SharedMemory` inhabited, so every `Memory` method matches on
local-or-shared, and the copying collector asserted `!is_shared_memory()`
on each heap access (`debug_assert!`, which the `test262` build profile
keeps, as it inherits `dev`). Splay, which collects constantly, rose 1.8%
in instructions with the feature alone (the runtime's Wasm byte-identical
to trunk's), and 1.0% after inlining `VMGcHeader::matches_kind`, which
could not inline across codegen units. The vendored Wasmtime now inlines
`matches_kind` and the copying heap's `vmmemory`, and checks that the GC
heap is unshared where it is attached or replaced, not on every access
(`vendor/wasmtime/ferroscript.patch`, recorded in its provenance); splay
then measures 0.9% fewer instructions than trunk.

`shared_memory::tests` checks this in `cargo test --lib`: one module with
GC arrays and structs, exceptions, a private memory and an imported shared
memory, instantiated in two stores on two threads; one thread parks in
`memory.atomic.wait32`, the other adds with `i32.atomic.rmw.add` and
`i64.atomic.rmw.add`, allocates GC objects, throws and catches, and wakes
it with `memory.atomic.notify`. Limits: Pulley and Winch on aarch64 do not
support threads (Ferroscript uses Cranelift); Wasmtime documents threads
as tier 2 (no security backports).

## Architecture

```
 agent cluster (one per program run or Test262 case; a browser's workers)
 ┌─────────────────────────────────────────────────────────────────────┐
 │ SharedMemory (wasm threads), created on the first SharedArrayBuffer │
 │   [ page 0 reserved | hdr block A | hdr block B | free ... ]        │
 │ host: block allocator, waiter lists, mailboxes (Mutex + Condvar)    │
 └──────────▲──────────────────────────▲───────────────────────────────┘
            │ imports                   │ imports
 ┌──────────┴───────────┐   ┌──────────┴───────────┐
 │ agent 0: Store       │   │ agent 1: Store       │   one thread each
 │  R (runtime) + unit  │   │  R (runtime) + unit  │
 │  M (accessor module) │   │  M (accessor module) │   M: on first use
 │  SAB wrapper ──handle──────────── SAB wrapper   │   GC objects stay
 └──────────────────────┘   └──────────────────────┘   per agent
```

- **Cluster.** A host object shared by the agents of one program
  (`Arc<Cluster>`). It creates its `SharedMemory` (32-bit, page 0 reserved,
  maximum 65,536 pages) when the first SharedArrayBuffer is allocated.
  Nothing exists before that.
- **Blocks.** A SharedArrayBuffer's data block is a 16-byte-aligned range
  of the shared memory, preceded by a 16-byte header whose first word is
  the current byte length (read and grown atomically; growable buffers
  reserve their maximum up front, so a block never moves and no view is
  invalidated by another agent's `grow`). The host allocates first-fit from
  a free list with coalescing and grows the memory a page range at a time;
  reused ranges are zeroed when allocated. The allocator is host state, not
  shared memory, so a block can only be reached through a handle.
- **Handles and lifetime.** The host's handle is an `Arc<Block>`. Each
  agent's SharedArrayBuffer object holds an `externref` whose host data is a
  clone of it; the collector drops that data when the wrapper dies, and the
  block returns to the free list when the last clone (in any agent, or in a
  message in flight) is dropped. This is the sentinel mechanism of
  `docs/weak-references.md`.
- **Accessor module M.** Wasm code can only address a memory its own module
  imports, and R must not import a shared memory (every program would then
  need one). M is a small fixed module (`shared_memory::ACCESSOR`) that
  imports the cluster's memory and exports two functions: `op(code, address,
  a, b) -> i64` (plain loads and stores of 8 to 64 bits, atomic loads,
  stores, read-modify-writes and compare-exchange of every width, and
  `memory.copy`/`memory.fill` within the shared memory) and `copy(direction,
  bytes, offset, address, length)` between shared memory and a GC byte
  array (R's `ArrayBufferBytes`, a canonical type both modules declare). The
  host instantiates M in an agent's store when that agent first needs a
  block (allocating one, or receiving one in a message).
- **Reaching the host and M without imports.** R declares four exported
  mutable `funcref` globals: `ferroscript.shared.alloc` and
  `ferroscript.shared.host` (host functions: allocation, block queries,
  wait, notify, waitAsync), and `ferroscript.shared.memory` and
  `ferroscript.shared.copy` (M's exports). Raw helpers `ref.cast` and
  `call_ref` them, as `fs_dynamic_compile` does with `$fs_dynamic_compiler`.
  A host that supports shared memory calls `shared_memory::enable` after
  instantiating a module, which sets the two host globals (a few
  microseconds; no memory is created); the host fills the M globals inside
  the first allocation, or when an agent first receives a block. A host that does not (any embedder of `compile`
  output that predates this) leaves them null, and `new
  SharedArrayBuffer` throws a TypeError ("SharedArrayBuffer is not
  supported by this host") instead of failing to instantiate. Adding
  imports would have broken every existing host.

## Runtime representation

A SharedArrayBuffer is an `Object` whose `value` is

```
struct SharedArrayBufferRecord {
    handle: anyref,       // the block's externref; keeps it alive
    base: i32,            // address of byte 0 in the shared memory
    byte_length: i32,     // fixed buffers: the length
    max_byte_length: i32, // growable buffers: [[ArrayBufferMaxByteLength]]
    growable: i32,
}
```

so `ArrayBuffer.prototype` methods, which require an `ArrayBufferRecord`,
reject it as the specification requires, and `IsSharedArrayBuffer` is one
`ref.test`.

Typed arrays and DataViews over it are the ordinary `Uint8ArrayRecord` and
`DataViewRecord` whose `buffer` is the SharedArrayBuffer object. Ordinary
code reads `buffer` through `fs_arraybuffer_record`, which now returns, on
its failure path only, a shared sentinel: an `ArrayBufferRecord` with empty
bytes and `detached` = 2. So **to every existing typed-array path a shared
buffer looks detached**, which those paths already handle without touching
bytes (a detached buffer's bytes are empty too): no trap is possible, and
no ordinary path gained an instruction. Shared support is added where those
paths report detachment or an out-of-range index:

- element reads and writes (`fs_uint8array_get_index`/`set_index`): in the
  out-of-range branch, `detached == 2` takes the shared path;
- `length`, `byteLength`, `byteOffset`: in their out-of-bounds branch;
- methods: in the branch that throws "out of bounds", the shared variant;
  methods whose elements go through the funnels above only need the
  validated length;
- DataView accessors: in the RangeError branch, where the length is the
  shared marker.

The receivers of `ArrayBuffer.prototype` (`byteLength`, `maxByteLength`,
`resizable`, `detached`, `resize`, `slice`, `transfer*`) use a strict
`fs_arraybuffer_this` that never returns the sentinel. This keeps shared
support independent of how ordinary buffers store their bytes (the
typedarray-perf lane is changing that); a shared buffer is simply never
one of those storages.

Element access on a shared view costs a `call_ref` into M per element (M is
a separate module, so Wasmtime cannot inline it), on top of the ordinary
validation that failed first. That is the price of keeping ordinary views
unchanged; shared-memory programs are dominated by synchronization anyway.

## Atomics

`Atomics.op(typedArray, index, value)` follows ValidateIntegerTypedArray,
ValidateAtomicAccess (ToIndex), value conversion (ToIntegerOrInfinity, or
ToBigInt), revalidation, then:

- **shared view:** one atomic instruction in M on `base + byteOffset +
  index × size`: `i32.atomic.rmw8/16.*_u`, `i32.atomic.rmw.*`,
  `i64.atomic.rmw.*`, `*.atomic.rmw*.cmpxchg`, `*.atomic.load*`,
  `*.atomic.store*`. Element offsets are naturally aligned (the buffer's base
  is 16-aligned and views are element-aligned), so the instructions never
  trap. The returned bits are sign-extended for signed kinds in R.
- **ordinary view:** the same operation on the element through the
  ordinary element funnels; one agent owns the buffer, so it is trivially
  atomic.

`isLockFree(n)` is true for 1, 2, 4 and 8 (all are Wasm atomics).
`pause(n)` validates `n` and returns.

### wait, notify, waitAsync

The specification keeps one WaiterList per (block, index) for the whole
agent cluster, holding synchronous waiters (blocked agents) and
asynchronous ones (pending `waitAsync` promises) in one FIFO order, which
`notify` must respect across both kinds. `memory.atomic.wait32/64` and
`memory.atomic.notify` implement only blocked threads, with Wasmtime's own
queue, so they cannot be mixed with promise waiters in that order. The
cluster therefore keeps the waiter lists in the host: one `Mutex` (the
critical section) and a `HashMap` from address to a `VecDeque` of waiters,
each sync waiter with its own `Condvar`.

- `wait`: under the lock, atomically load the cell, compare, enqueue, then
  `Condvar::wait_timeout` until notified or timed out; "ok", "not-equal" or
  "timed-out". The host call is the agent's blocking point, so the crossing
  costs nothing that matters. An agent whose [[CanBlock]] is false gets a
  TypeError before any of this.
- `notify(count)`: under the lock, remove up to `count` waiters from the
  front; wake sync ones (flag + condvar) and post async ones to their
  agent's mailbox. Returns the number removed. On a non-shared buffer it
  returns 0 without touching the host.
- `waitAsync`: the same comparison; "not-equal" and a zero timeout resolve
  synchronously (`{async: false}`); otherwise the runtime keeps a new
  promise in an agent-wide slot array (`$fs_atomics_promises`) under an id,
  and the host keeps an async waiter in the same list (with the store's
  settled-queue and the id) plus the deadline in the store's state; the
  result is `{async: true, value: promise}`. A notify moves the id to that
  store's settled queue. When the microtask queue is empty and the agent
  has pending waiters, the drain asks the host for the next settled one
  (`HOST_POLL`): a queued id ("ok"), else the expired deadline that comes
  first ("timed-out"; the waiting agent checks its own deadlines, so there
  is no timer thread). It blocks only if the agent can block and something
  can still settle (a deadline, or another store attached to the memory);
  a waiter nothing can wake does not keep a program alive. Settling
  resolves the promise, which is the resolve job of the specification run
  as a task, and resets the microtask turn budget, as for an HTTP event.
  The check sits in the drain's empty-queue branch: no work per job.

### Timers

The translator lowers every call named `setTimeout` to the runtime's
`set_timeout`, which used WASI pollables that no host here drives ("timers
unsupported in the demo host" trapped). With shared memory support enabled
by the host, `set_timeout(callback, ms)` adds a host entry without a cell
(`HOST_TIMER`) next to the waitAsync waiters; the poll returns it when its
deadline passes, and the callback runs as a task, in deadline order, with
its exception reported (`fs_microtask_run`). `clearTimeout` does not exist
yet, and the WASI path remains for other hosts.

## Hosts

- **CLI** (`run`, whole or linked): one cluster per run; the program is the
  only agent and can block. SharedArrayBuffer works without agents.
- **Test262 executor.** One cluster per case. `$262.agent.start(source)`
  spawns a thread with its own `Store`, the Test262 runtime and a unit
  compiled from an agent prelude, the source and an epilogue that takes the
  broadcast, and returns once it runs. Units compile on one process-wide
  compiler thread that keeps the Test262 runtime, and the runtime's
  compiled module is kept per engine, so a further agent costs a unit
  compilation and an instantiation.
  `broadcast(sab, n)` hands the block (an `Arc<Block>`, never a GC object)
  and the number to every agent's mailbox and waits until all have taken
  it; the agent's prelude wraps it in a new SharedArrayBuffer object of its
  own store and calls the `receiveBroadcast` callback, then runs its event
  loop. `report` strings go to a cluster queue that `getReport` pops.
  When a case ends, the cluster is closed: blocked agents are woken and
  stop; agents stuck in a busy loop cannot be interrupted without epoch
  checks in every loop (a cost for all programs), so their threads are
  detached and end with the batch process.
- **Browser.** Each worker is an agent with its own store; the cluster's
  memory is a `WebAssembly.Memory({shared: true})` posted to workers, which
  instantiate M against it. The window agent has [[CanBlock]] false;
  `waitAsync` resolutions arrive as tasks. Allocation and waiter lists need
  the same host functions (in the page's host, guarded by a lock in shared
  memory or a coordinating worker).

- **CLI.** `setTimeout` works (Timers), `$262` does not exist.

## Cost model

| Program | Cost |
| --- | --- |
| No SharedArrayBuffer | Code size of the new built-ins (measured below). No shared memory, no M; each store's host state is a few empty fields and one small `Arc` (the waitAsync settled queue). Ordinary typed-array and DataView paths: unchanged instructions; the failure paths gained a compare. |
| First SharedArrayBuffer | `SharedMemory::new` (a 4 GiB + guard virtual reservation, no committed pages), compiling M once per engine (cached), instantiating it in the store. |
| Each SharedArrayBuffer | One host call to allocate, one for the handle; a 48-byte record. Data: the block plus a 16-byte header, in shared memory. |
| Shared element access | Ordinary validation (fails), shared branch, one `call_ref` into M. |
| Atomics on a shared view | Argument validation, one `call_ref`, one atomic instruction. |

## Limits and gaps

- One cluster's shared memory is 32-bit: at most about 4 GiB of
  SharedArrayBuffer data in total, and each buffer's length and maximum
  are below 2^31 like ArrayBuffer's in this runtime. A growable buffer
  reserves its maximum when created.
- A block's pages stay committed after it is freed, until the cluster ends
  (they are reused; the memory cannot shrink).
- Agents in busy loops are not interrupted (above).
- `Uint8Array.prototype.toBase64`, `toHex`, `setFromBase64` and
  `setFromHex` report a shared view as out of bounds.
- Same-type element copies between a shared and an ordinary view through
  `set`, `slice` and the constructors move raw bytes; `toReversed` and the
  other value-based methods may canonicalize float NaN payloads, which the
  specification allows.
- The browser host and its Web Worker agents are a design only: it needs
  the two host functions (allocation in shared memory with a lock, and
  waiter lists shared by workers) and a non-blocking `HOST_POLL` that
  returns to the event loop.
- Hosts other than `run` and the Test262 executor (`serve`, the REPL, the
  comparison harness) do not call `shared_memory::enable` yet, so there
  `new SharedArrayBuffer` throws its TypeError.
- The free list is first fit over a `BTreeMap`: allocation is linear in the
  number of free ranges.

## Test262 adapter edits

Kept minimal; listed here as they land:

- `scripts/test262.py`: the structured Ferro executor no longer blocks
  `$262.agent` or the `CanBlockIsTrue`/`CanBlockIsFalse` flags (other
  engines and adapters still do); a `CanBlockIsFalse` test's harness starts
  with `__fs_test262_agent(9, 0);`, which clears [[CanBlock]], so the flag
  reaches every execution path, single-case retries included (12 lines).
- `scripts/test262-bootstrap.js`: `$262.agent` (start, broadcast,
  getReport, sleep, monotonicNow) when the executor binds
  `__fs_test262_agent`, and a global `setTimeout` there, which
  `atomicsHelper.js` prefers to its microtask loop (23 lines).
- `src/conformance.rs`: `shared_memory::enable` after both instantiations,
  `test262_agents::instrument` in `instrument`, `test262_agents::finish`
  after a case runs, and `compile_options` made `pub(crate)` (8 lines).
- Not protected, but judged: `src/feature_use.rs` audits
  `__fs_test262_agent` as harmless for the RegExp elision, like the realm
  hooks; `src/realms.rs` lists `$fs_atomics_promises` as agent state.

## Steps

1. This design; Wasmtime's `threads` feature and the platform test.
2. Host cluster, allocator, accessor module, `shared_memory::enable`, and
   the runtime's globals and call helpers.
3. SharedArrayBuffer and its prototype.
4. Typed arrays and DataViews over shared memory.
5. Atomics (all but wait/waitAsync/notify).
6. wait/notify, [[CanBlock]] and `$262.agent`.
7. waitAsync and the agent event loop.

## Measurements

Shared host (other agents running), `test262` profile, 2026-10-30, trunk
`cdfb6c5` merged (Test262 rows; the instruction rows were measured with
`25c3652` merged and repeated by the gate below).

Test262 (selections below; "trunk" is the recorded `trunk-status.json`):

| Selection | Configuration | Pass | Trunk | Lost |
| --- | --- | ---: | ---: | ---: |
| The lane's 542 files (Atomics, SharedArrayBuffer, SAB variants of TypedArray*, ArrayBuffer, DataView, agents, CanBlock) | unoptimized | 1,080 / 1,080 | 0 | 0 |
| `built-ins/Atomics` | unoptimized | 760 / 760 | 0 | 0 |
| The lane's files, TypedArray, TypedArrayConstructors, ArrayBuffer, DataView, Promise, async functions, `for await`, `Array.fromAsync`, AsyncGeneratorPrototype, FinalizationRegistry, WeakRef, integrity levels, every file using `createRealm`/`evalScript`/`cross-realm` | shipping | 11,974 / 11,985 | 10,782 | 0 |
| The lane's 542 files | shipping | 1,080 / 1,080 | 0 | 0 |
| Stratified sample | shipping | 555 / 559 | 551 | 0 |

`scripts/perf-gate.py` against trunk `cdfb6c5` (CPUs 10 and 11, one score
repetition):

| Workload | Instructions | Output | Compile instructions |
| --- | ---: | ---: | ---: |
| raytrace | +0.1% | +1.3% | +1.2% |
| richards | -0.1% | +1.3% | +1.2% |
| navier-stokes | -0.5% | +1.3% | +1.2% |
| deltablue | +0.2% | +1.3% | +1.2% |
| splay | -1.1% | +1.8% | +1.3% |
| crypto | +0.2% | +1.2% | +1.1% |
| `print(1)` | | +1.9% | +1.3% |

Wall-clock scores moved by -39% to +50% between workloads in the same run
with flat instruction counts (host load); an earlier run's richards -17.6%
did not reproduce when the two CLIs ran alternately on one CPU (977/973,
914/920, 934/934, 933/964).

Code size of `print(1)` (whole module): 890,545 to 907,419 bytes, +16,874
(+1.89%): code about +9,600, data +3.5 KB (property names and error texts, each
stored once), function names +2.4 KB, element declarations +0.6 KB.

Data layout: the block's 44 new strings (1.7 KB) are added when a module
is finished (`shared_memory::TEXTS`, read through `fs_shared_text`), after
every prelude and program string. In the `wasm!` data they moved every later
name's offset, and the lookup caches hash offsets: trunk's runtime plus only
those strings measured splay +1.8% in instructions.

Instructions per operation (`perf stat -e instructions:u`, a loop of
200,000 inside a function minus the same program with 0, whole modules):

| Operation | Instructions |
| --- | ---: |
| `ta[i]` read, ordinary Int32Array: trunk / this branch | 1,215 / 1,201 |
| `ta[i] = i`, ordinary Int32Array: trunk / this branch | 1,374 / 1,363 |
| `ta[i]` read, Int32Array over a SharedArrayBuffer | 1,655 |
| `ta[i] = i`, over a SharedArrayBuffer | 1,831 |
| `Atomics.add`, ordinary / shared | 4,123 / 4,428 |
| `Atomics.load`, shared | 4,305 |
| `new SharedArrayBuffer(64)` and its collection | 10,933 |

A shared element access pays the failed ordinary checks, the shared branch
and one `call_ref` into the accessor (about 480 instructions); Atomics
calls are dominated by the call and argument handling.

Memory: 20,000 dropped 1 MiB buffers with 200 MiB kept live peaked at 478
MiB with allocation-driven collections and 2,045 MiB without them; 32,000
dropped 64 KiB buffers (2 GiB allocated) with 20 MiB live peaked at 209 MiB
(`run --link runtime`, whose `print(1)` peaks at 80 MiB).

Agents (Test262 executor, a fresh process, CPUs 20-23): starting four
agents took 120-167 ms, the first including the Test262 runtime's load on
the agent compiler thread; a broadcast and four reports took 4 ms. Running
`built-ins/Atomics` (760 variants, many with agents and 100 ms+ sleeps)
took 57 s with four workers.
