# Automatic Live Host-Side Tier-2 Specialization on Real Traffic

`src/tier2.rs`, `src/unikernel_dynamic.rs`, and `crates/unikernel-host/src/dynamic.rs`
implement automatic feedback-directed Tier-2 specialization for `offscript vm serve`
and `offscript serve`. Every worker begins serving traffic immediately in compiled
Tier-1 native Wasm (zero Tier-0 interpreter cold penalty), harvests live inline-cache
(IC) shapes and dynamic call targets from linear memory once a function crosses a
lightweight heat threshold (`64` calls by default), compiles a specialized `.cwasm`
on an asynchronous host worker thread (`0 KiB/VM` guest compiler RSS, zero
request-turn pause), shares compiled `.cwasm` artifacts across workers through a
bounded host cache, and atomically swaps the candidate's `$fs_scalar_code_table`
slot at an empty-stack turn boundary.

The [automatic branch guidance](automatic-branch-guidance.md) pass also
uses the heat window to guide the layout of promoted code.

## Architecture and Execution Lifecycle

1. **Scoped Tier-1 instrumentation (`tier2::CompileScope`).**
   Server and VM builds enter `CompileScope`, enabling `instrument_split_unit`
   (for `--link runtime` entry units and dynamically loaded ES modules) and
   `instrument_whole_module` (for host `offscript serve` and for VM
   `--whole-program` with `OFFSCRIPT_LIVE_TIER2=1`).
   One-shot CLI `offscript compile`, `offscript run`, and Test262 runs execute
   outside `CompileScope` and remain byte-identical unless `OFFSCRIPT_LIVE_TIER2=1`
   is explicitly set.
2. **Zero-allocation linear-memory heat ring.**
   Up to `MAX_TIER2_CANDIDATES = 64` scalar bodies (`$fs_scalar_body_*`) per unit
   receive:
   - an entry check against an 8-byte `[count: u32, queued: u32]`
     cell in a unit-local linear-memory control block (`offscript.tier2.ctrl`);
   - 8-byte `[primary_tag: i32, secondary_tag: i32]` call-IC cells on dynamic
     scalar calls (`$fs_call_scalar0..3` / `$fs_unit_callback0..3`)
   - up to eight 8-byte branch counter pairs following the call cells
   - indirect intra-unit dispatch through `$fs_scalar_code_table` so a table swap
     takes effect immediately for all callers while Tier-2 self-recursion stays a
     direct Wasm `call`.
   Crossing `DEFAULT_HEAT_THRESHOLD = 64` (`OFFSCRIPT_TIER2_THRESHOLD`) enqueues a
   16-byte descriptor `(cand_idx, prop_base, packed_lens, call_base)` into the
   64-entry ring once (`queued = 1`) and stops calling `$fs_tier2_bump`. Neither
   the ring nor the IC cells hold Wasm GC references.
3. **Empty-stack turn-boundary harvest (`poll_live_tier2` / `poll_host_whole_turn`).**
   At the end of an HTTP turn, when the Wasm stack is empty:
   - Single-turn stateless-reset VMs (`tier2_turns_since_reset < 2`) return
     immediately before touching linear memory (`0` host calls, `0` extra CoW
     dirty pages).
   - `DynamicGuestState` (`prepare_tier2_before_l1`) and `HostTier2State` cache
     `wasmtime::Memory` and `$fs_watch_epoch` `wasmtime::Global` handles once so
     steady-state turns perform zero export hash-table lookups, zero `rdtsc`
     reads, and zero allocations—scanning `ring_write != ring_read` in a single
     linear-memory slice (`< 10 ns` per turn when idle).
   - Newly hot ring entries submit their windows of 32-byte property cells,
     8-byte call cells and 8-byte branch pairs via `HOST_OP_DYNAMIC_COMPILE`
     (`REQ_SUB_SUBMIT_TIER2`).
4. **Asynchronous host compilation and cross-worker `.cwasm` caching.**
   `submit_tier2_job` harvests `Tier2Feedback`, computes a canonical SHA-256
   feedback digest, probes `BoundedArtifactCache` (`(profile, unit_uid, cand_idx,
   feedback_digest)`), and on a miss enqueues a non-blocking `BgJob` onto a
   2-thread `offscript-tier2-bg-{0,1}` Cranelift worker pool (`< 2 µs` submission
   time). Subsequent workers with matching IC feedback and branch directions hit
   `BoundedArtifactCache` immediately (`ACTION_TIER2_READY`, `0 ms` compile).
   For `--whole-program`, `whole-<tag>.tier2` binary sidecars (`FST2TPL2`) persist
   `Tier2UnitTemplates` alongside `whole-<tag>.cwasm` across server restarts.
5. **Guest `W^X` `RX` installation and atomic table swap.**
   When `REQ_SUB_POLL_TIER2` (throttled to `<= 1` poll per `0.5 ms`) delivers a
   ready `.cwasm`, the guest copies it into a `PML4[1..256]` `W^X` `RX`
   `DynamicCodeBuffer`, deserializes and links the Tier-2 `Instance` against
   `(rt_inst, owner_inst)`, saves the Tier-1 `Func` for instant rollback, and
   atomically overwrites `$fs_scalar_code_table[code_idx]`.

## Guarded Specialization and Deoptimization Safety

Every specialized site preserves full ECMAScript observable semantics through an
inline guard that falls back to the general Tier-1 runtime helper on any miss:

- **Own data reads & stores (`SiteFeedback::OwnData`, 1–3 shapes).**
  Guards `br_on_cast (ref $Object)`, `$Object.$value == null` (excluding Arrays,
  TypedArrays, and collections), non-null `$PropertyMap.$shape`, and compact
  `$PropertyShape.$id + 1 == shape_word` (primary plus up to 2 polymorphic IC
  secondaries), then loads/stores `$PropertyValuesArray[slot]` directly (and
  unboxes `(ref $Number)` inline for `$fs_property_split_at`).
- **Dominating local-receiver `$PropertyValuesArray` hoisting.**
  When a local receiver is read `>= 2` times with a monomorphic own-data shape,
  the first guard caches `$PropertyValuesArray` in `$fs_t2_vals0..1`; dominated
  reads skip redundant `$Object`, `$value`, and `$PropertyShape` loads. Any
  `local.set`/`local.tee`, property store, `struct.set`/`array.set`, call (except
  pure `$fs_box_number` / `$new_number`), loop header, `try` boundary, or
  effectful branch merge flushes `$fs_t2_vals0..1` to `null` so mid-function
  callee shape mutations are always observed.
- **Watched prototype-chain negative absence (`SiteFeedback::NegativeAbsence`).**
  Folds known-absent optional property reads (`vnode.__c`, `props.ref`,
  `opts.hook`) to `ref.null any` (`undefined`, distinct from `null`) guarded by
  `global.get $fs_watch_epoch == watch_epoch`, receiver `shape_word`, and watched
  prototype identity (`first_proto_id | 0x4000_0000`).
- **Watched inherited prototype data (`SiteFeedback::InheritedData`).**
  Follows 1 or 2 `$Object.$own_prototype` hops guarded by `$fs_watch_epoch`,
  receiver `shape_word`, and prototype `anchor_id`.
- **Mono/bimorphic dynamic call dispatch & small-callee cloning.**
  Guards `br_on_cast (ref $Function)`, same-realm `PLAIN` flags, and strict-mode
  compatibility, then branches on `$Function.$func == c0` (and optional `c1`).
  Same-unit `PLAIN` callees `<= 60` Wasm instructions are cloned into the Tier-2
  module (`$fs_t2_cloned_callee_{code}`) so Cranelift (`Inlining::Yes`) inlines
  them across the dynamic call site; larger targets tail-call via
  `return_call_indirect $fs_scalar_code_table`.
- **Epoch invalidation and bounded retention (`AGENTS.md`).**
  If prototype mutation bumps `$fs_watch_epoch`, `poll_live_tier2` reverts
  epoch-dependent slots back to their saved Tier-1 `Func` and allows at most one
  re-specialization (`MAX_TIER2_VERSIONS_PER_FUNC = 2`). All caches carry hard
  caps:
  - `BoundedTemplateRegistry`: `256` units / `32 MiB`
  - `BoundedArtifactCache`: `256` `.cwasm` entries / `16 MiB`
  - `Tier2BgPool`: `64` in-flight jobs, `2` worker threads
  - Guest `DynamicGuestState`: `128` units, `2 MiB` `tier2_code_bufs` per VM
    (scrubbed cleanly on `reset_to_template` / `reset_vm_state`).

## Bare-Metal `/dev/offscript-ring` Benchmarks

All benchmarks ran serialized under `flock /tmp/offscript-ring-bench.lock` on an
idle AMD Ryzen 9 7950X (Linux 7.3, `offscript_ring` CPL3 hardware backend,
`test262` profile) with server workers pinned to `taskset -c 12-15` and
`http-bench` pinned to `taskset -c 6-11` (3 timed 2.0 s rounds per route after
connection warmup; medians reported).

### 1. Polymorphic JS + VNode SSR Micro-App (`poly_ssr.js`)

Exercises 3-way polymorphic catalog item shapes, watched negative-absence
optional fields (`item.hook`, `opts.transform`, `node.ref`, `node.__c`),
dominating local-receiver `$PropertyValuesArray` hoisting, and bimorphic dynamic
pricing callbacks (`192` rendered cards/request):

| Mode | Workers | Arm | Cold-5 `req/s` (`VM µs`) | Transition-50 `req/s` | Steady `/ssr` `req/s` | Steady `/ssr` `VM µs/req` | Steady `/ssr` `insns/req` | Steady `/fixed` `req/s` | Bg Compiles / Cache Hits | Steady RSS / PSS (`MiB`) |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Split `L0+L1` | 1 (`c=16`) | Tier-1 (`TIER2=0`) | 2,797.0 (`216.4`) | 8,503.7 | 29,493.9 | 25.77 | 646,376 | 87,481.4 | `0 / 0` | `131.2 / 128.9` |
| Split `L0+L1` | 1 (`c=16`) | **Live Tier-2 (`TIER2=1`)** | 1,596.6 (`244.4`) | 4,415.4 | **30,612.7 (`+3.8%`, peak `32,366`)** | **23.40 (`-9.2%`)** | **574,113 (`-11.2%`)** | 86,151.8 | **`3 / 0`** | **`126.4 / 124.2`** |
| Split `L0+L1` | 4 (`c=64`) | Tier-1 (`TIER2=0`) | 3,064.8 (`199.6`) | 7,287.1 | 108,320.3 | 26.56 | 647,236 | 135,654.6 | `0 / 0` | `132.9 / 130.6` |
| Split `L0+L1` | 4 (`c=64`) | **Live Tier-2 (`TIER2=1`)** | 1,816.1 (`223.0`) | 4,741.2 | **115,582.9 (`+6.7%`, peak `117,850`)** | **24.26 (`-8.7%`)** | **575,357 (`-11.1%`)** | 132,887.8 | **`3 / 9`** | **`137.1 / 134.8`** |
| `--whole-program` | 1 (`c=16`) | Tier-1 (`TIER2=0`) | 2,886.6 (`222.0`) | 8,711.6 | 29,842.2 | 24.31 | 566,865 | 86,525.4 | `0 / 0` | `114.7 / 112.5` |
| `--whole-program` | 1 (`c=16`) | **Live Tier-2 (`TIER2=1`)** | 1,666.3 (`263.4`) | 4,774.5 | **31,652.1 (`+6.1%`)** | **24.21 (`-0.4%`)** | **550,497 (`-2.9%`)** | 86,100.4 | **`2 / 0`** | `123.8 / 121.5` |
| `--whole-program` | 4 (`c=64`) | Tier-1 (`TIER2=0`) | 2,783.0 (`223.4`) | 7,360.1 | 109,370.1 | 26.19 | 569,551 | 118,442.4 | `0 / 0` | `89.8 / 87.4` |
| `--whole-program` | 4 (`c=64`) | **Live Tier-2 (`TIER2=1`)** | 1,342.4 (`267.6`) | 5,805.6 | 109,302.1 (`-0.1%`) | **25.46 (`-2.8%`)** | **553,079 (`-2.9%`)** | **127,694.9 (`+7.8%`)** | **`2 / 5`** | `110.6 / 108.3` |

In default `Split L0+L1` mode, Tier-1's unit-local `$fs_unit_read_at` caches only
one monomorphic own-data shape inline and crosses into `runtime.cwasm` on every
2nd/3rd polymorphic shape, watched `undefined` absence read, and bimorphic
callback. Live Tier-2 eliminates **71.9K–72.3K instructions per request
(`-11.1%` to `-11.2%`)**, lowers guest execution time by **`-8.7%` to `-9.2%`**,
and raises 4-worker throughput from **`108.3k` to `115.6k req/s` (`+6.7%`)**,
while Workers 1–3 reuse Worker 0's 3 compiled `.cwasm` modules via `9` cache hits
(`0` redundant Cranelift compilations).

### 2. Real-World Hono + Zod + Preact SSR Application (`app.mjs`)

Full unmodified `Hono` router + middleware, `Preact` + `preact-render-to-string`
catalog SSR (`/ssr?category=compute`), `Zod` JSON payload validation (`POST /json`),
and `/fixed` (`30` dynamically loaded ES module units / `373` instrumented
candidates in default Split `L0+L1` mode; `1` unit / `64` candidates in
`--whole-program`):

| Mode | Workers | Route | Tier-1 `req/s` | Live Tier-2 `req/s` | Δ `req/s` | Tier-1 `VM µs` | Tier-2 `VM µs` | Tier-1 `insns/req` | Tier-2 `insns/req` | Bg Compiles / Cache Hits | Steady PSS (T1 → T2 `MiB`) |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Split `L0+L1` | 1 (`c=16`) | `/ssr?category=compute` | 5,272.0 | **5,350.7** | **`+1.5%`** | 178.69 | **176.07** | 2,719,693 | **2,699,090 (`-20.6K`)** | `37 / 0` | `141.1 → 160.2` |
| Split `L0+L1` | 1 (`c=16`) | `POST /json` | 23,710.1 | 21,468.9 | `-9.5%` | 32.99 | 36.64 | 406,469 | **406,210** | `37 / 0` | `141.1 → 160.2` |
| Split `L0+L1` | 1 (`c=16`) | `/fixed` | 38,626.4 | 37,619.9 | `-2.6%` | 16.59 | 17.33 | 254,665 | 256,042 | `37 / 0` | `141.1 → 160.2` |
| Split `L0+L1` | 4 (`c=64`) | `/ssr?category=compute` | 20,716.4 | **20,841.6** | **`+0.6%` (`p99 -20%`)** | 182.03 | **178.89** | 2,719,072 | **2,697,806 (`-21.3K`)** | **`37 / 72`** | `149.9 → 195.8` |
| Split `L0+L1` | 4 (`c=64`) | `POST /json` | 86,775.5 | 80,686.1 | `-7.0%` | 34.42 | 38.40 | 407,448 | **406,882** | `37 / 72` | `149.9 → 195.8` |
| Split `L0+L1` | 4 (`c=64`) | `/fixed` | 132,651.1 | 121,745.0 | `-8.2%` | 18.48 | 20.37 | 256,633 | 259,208 | `37 / 72` | `149.9 → 195.8` |
| `--whole-program` | 1 (`c=16`) | `/ssr?category=compute` | 5,617.8 | 5,549.5 | `-1.2%` (`p99 -12%`) | 166.28 | 169.24 | 2,611,004 | 2,611,221 | `10 / 0` | `129.2 → 147.0` |
| `--whole-program` | 1 (`c=16`) | `POST /json` | 24,586.5 | 22,886.6 | `-6.9%` | 31.24 | 34.01 | 411,255 | 437,921 | `10 / 0` | `129.2 → 147.0` |
| `--whole-program` | 1 (`c=16`) | `/fixed` | 37,928.6 | **38,317.6** | **`+1.0%`** | 16.67 | 17.04 | 262,813 | 263,895 | `10 / 0` | `129.2 → 147.0` |
| `--whole-program` | 4 (`c=64`) | `/ssr?category=compute` | 22,015.6 | 21,757.6 | `-1.2%` (`p99 -12%`) | 169.64 | 172.46 | 2,610,713 | 2,611,749 | **`10 / 20`** | `112.5 → 139.9` |
| `--whole-program` | 4 (`c=64`) | `POST /json` | 88,990.5 | 84,724.0 | `-4.8%` | 33.18 | 35.28 | 412,351 | **412,194** | `10 / 20` | `112.5 → 139.9` |
| `--whole-program` | 4 (`c=64`) | `/fixed` | 112,187.9 | **124,754.2** | **`+11.2%`** | 21.67 | **19.81** | 268,393 | **266,576** | `10 / 20` | `112.5 → 139.9` |

On default `Split L0+L1` `/ssr?category=compute`, Live Tier-2 specializes `91`
property sites, folds `13` watched negative-absence checks (such as Preact's
optional `vnode.__c` / `props.ref` probes), hoists `2` dominating local
receivers, and specializes `39` dynamic call sites across `37` hot functions—
saving **`20.6K–21.3K instructions/req`**, cutting `VM µs/req` from `182.03` to
`178.89 µs`, improving throughput to `20,841.6 req/s`, and tightening 4-worker
`p99` latency by **`20%` (`7.41 → 5.93 ms`)** with **`72` cross-worker `.cwasm`
cache hits**.

### 3. 100-VM Multi-Tenant Density & Zero Guest Compiler RSS (`density_bench 100 4 4`)

| Phase | Metric | Measured on `/dev/offscript-ring` (`100` live VMs, `4` cores) |
|---|---|---:|
| Phase A: Shell Create + `L0+L1` Restore | Amortized restore latency | **`19.0 µs/VM`** (`1.90 ms` wall, `0` idle OS threads) |
| Phase A: Idle Warm Footprint | Per-VM RSS / PSS / **`PrivDirty`** | **`115.7 KiB` / `39.5 KiB` / `22.6 KiB`** (`0 KiB/VM` guest compiler RSS) |
| Phase B: Warm Steady-State Turns (Turns 2..4) | Throughput & turn latency | **`684,932 req/s`** (`p50 = 3 µs`, `p99 = 10 µs`, `max = 12 µs`) |
| Phase C: `reset_and_reclaim_idle` | Post-reclaim per-VM `PrivDirty` | **`22.8 KiB/VM`** (`10.35 ms` across 100 VMs) |
| Phase D: Zero-`mmap` Cross-Tenant Hot-Swap | `swap` / `swap + req` latency | **`p50 = 14 µs, p99 = 16–25 µs`** / **`p50 = 55–56 µs`** |
| Teardown Hygiene | `/sys/module/offscript_ring/parameters/{vms,pinned_pages,table_pages}` | **`0, 0, 0`** |

## Cost-Model Profitability Gate (`Tier2Feedback::is_profitable`) and Unified Results

- **Cross-instance `vmctx` profitability filter (`src/tier2.rs`).**
  Each specialized candidate links as its own tiny Wasm `Instance` importing
  owner helpers (`offscript.tier2.f.*`) and runtime intrinsics. In the unified
  stack:
  1. `Tier2Feedback::is_profitable` scores harvested feedback and skips
     candidates (`score < 4`) that only perform 1–2 monomorphic own-data reads
     already handled inline by Tier-1's unit-local `$fs_unit_read_at` PIC, while
     compiling candidates with 2–3-shape polymorphic reads, watched
     `NegativeAbsence` / `InheritedData` folds, `>= 3` own-data reads eligible
     for `$PropertyValuesArray` hoisting, or cloned/bimorphic dynamic callees.
  2. `--whole-program` and `--standalone` builds keep monolithic whole-module
     direct-call Cranelift inlining unobstructed by default (`whole_program_enabled`
     is opt-in via `OFFSCRIPT_LIVE_TIER2=1`), while `offscript vm serve` (Split
     `L0+L1`) and `offscript serve` enable Live Tier-2 automatically.
- **Unified Split `L0+L1` 4-worker results (Option 1a + Option 2 `is_profitable`, `c = 64`):**
  - **`poly_ssr.js` `/ssr?category=compute`:** Option 1a (`spec_inline` +
    `js_scalar`) raises Split `L0+L1` Tier-1 from `108,320` to **`118,566 req/s`**
    (`25.3 µs` VM, `145.2 MiB` PSS), and Live Tier-2 (`1` profitable background
    compile, `11` polymorphic prop sites, `2` negative-absence folds, `1` hoisted
    receiver) pushes it to **`132,532 req/s` (`+11.8%` vs unified Tier-1, `+22.4%`
    vs pre-unified `108,320 req/s`, `21.8 µs` VM, `134.2 MiB` PSS)** while `/fixed`
    compiles `0` candidates (`354,091 req/s`, `3.2 µs` VM).
  - **`app.mjs` (30-unit Hono + Preact + Zod, Split `L0+L1`):** `is_profitable`
    cuts background compiles from `37` down to **`9`** (`/ssr`), **`10`** (`/json`),
    and **`1`** (`/fixed`), raising `/ssr` to **`21,177 req/s`** (`178.3 µs` VM,
    `183.8 MiB` PSS vs `195.8 MiB`), restoring `POST /json` to **`86,486 req/s`**
    (eliminating the `-7.0%` unfiltered regression), and raising `/fixed` to
    **`150,958 req/s`** (`17.4 µs` VM, `170.2 MiB` PSS, `+24.0%` over unfiltered
    `121,745 req/s`).
- **Per-unit multi-function Tier-2 `.cwasm` coalescing + unit-local IC/callback leaves (`specialize_unit_batch_wasm`).**
  Instead of compiling each hot function into its own isolated single-function `.cwasm` `Instance` (and stripping unit-local IC helpers down to cross-`vmctx` `runtime.cwasm` calls):
  1. **Single `vmctx` multi-function unit batching (`MAX_UNIT_BATCH_REBUILDS = 1`).**
     `poll_live_tier2` drains all newly hot candidates per unit into `unit.hot_set` and submits a single unit-level `REQ_SUB_SUBMIT_TIER2` batch. `select_profitable_unit_batch` selects anchor candidates whose net benefit exceeds the cross-`vmctx` boundary (`score >= 6` in `SplitUnit`, `score >= 4` in `WholeModule`, accounting for `-2` per non-local `owner_functions` cross-`vmctx` call) and computes a fixed-point sibling call closure (`score >= 2`) so co-hot caller/callee pairs share **one** `.cwasm` and **one** Wasmtime `Instance` (`1` `vmctx`, `0` superseded `DynamicCodeBuffer` retention, deterministic cross-worker cache/in-flight deduplication keys).
  2. **Direct intra-batch sibling calls & Cranelift cross-sibling inlining.**
     `rewrite_direct_calls_to_candidates` keeps direct Wasm `call` / `return_call` instructions between all co-hot siblings in the batch (including inside `$fs_t2_cloned_callee_*`), and specialized dynamic call sites whose target is in the same batch emit direct `return_call $fs_scalar_body_*` so Cranelift (`Inlining::Yes`) inlines across specialized sibling functions without `$fs_scalar_code_table` indirection.
  3. **Unit-local inline IC & callback leaves inside Tier-2 `SplitUnit` modules.**
     `LocalHelperNeeds` emits `< 250 B` Cranelift-inlinable `$fs_unit_read_at`, `$fs_unit_method_at`, `$fs_unit_split_at`, `$fs_unit_store_at`, `$fs_unit_store_other_shape`, and `$fs_unit_callback0..3` leaves directly inside `SplitUnit` Tier-2 modules (`src/lookups.rs`, `src/call_protocol.rs`), avoiding ~45-instruction cross-`vmctx` `runtime.cwasm` calls on unspecialized sites and cloned callees.

### 4. Coalesced Multi-Function Live Tier-2 vs Single-Function Tier-2 (`Split L0+L1`, `/dev/offscript-ring`)

| Workload / Route (`Split L0+L1`) | Tier-1 (`TIER2=0`) | Unfiltered 1-Fn Tier-2 (`3af19218`) | Filtered 1-Fn Tier-2 (`cb8c61395`) | **Coalesced Unit-Batch Tier-2** | Compiles (`Unfiltered → 1-Fn → Coalesced`) | 4W Steady PSS (`Unfiltered → Coalesced`) |
|---|---:|---:|---:|---:|---:|---:|
| `poly_ssr.js` `/ssr` (`1W`, `c=16`) | `29,512.9 req/s` (`24.2 µs`, `570.1K insns`) | `30,612.7 req/s` (`23.4 µs`, `574.1K insns`) | — | **`33,166.2 req/s` (`+12.4%`, `20.5 µs`, `480.3K insns`, `-15.7%`)** | `3 → 1 → 1` (`1` install) | — |
| `poly_ssr.js` `/ssr` (`4W`, `c=64`) | `117,797.5 req/s` (`25.2 µs`, `131.8 MiB`) | `115,582.9 req/s` (`24.3 µs`, `134.8 MiB`) | `132,532.0 req/s` (`21.8 µs`, `134.2 MiB`) | **`134,591.7 req/s` (`+14.3%`, `21.3 µs`)** | `3 → 1 → 1` (`3` hits, `4` installs) | `134.8 → 133.8 MiB` (`+2.0 MiB` vs T1) |
| `poly_ssr.js` `/fixed` (`4W`, `c=64`) | `355,169.5 req/s` (`3.1 µs`) | `132,887.8 req/s` | `354,091.0 req/s` (`3.2 µs`) | **`357,098.2 req/s` (`+0.5%`, `3.1 µs`)** | `3 → 0 → 0` (`0` installs) | `134.8 → 131.4 MiB` |
| `app.mjs` `/ssr` (`1W`, `c=16`, 30 units) | `5,338.6 req/s` (`174.7 µs`, `2,477.5K insns`) | `5,350.7 req/s` (`176.1 µs`, `2,699.1K insns`) | — | **`5,381.3 req/s` (`+0.8%`, `173.0 µs`, `2,454.9K insns`, `-22.6K`)** | `37 → — → 1` (`1` install) | `160.2 → 157.8 MiB` (`1W`) |
| `app.mjs` `/ssr` (`4W`, `c=64`, 30 units) | `21,031.0 req/s` (`179.0 µs`, `178.2 MiB`) | `20,841.6 req/s` (`178.9 µs`, `195.8 MiB`) | `21,177.0 req/s` (`178.3 µs`, `183.8 MiB`) | **`21,196.1 req/s` (`+0.8%`, `177.5 µs`)** | **`37 → 9 → 1` (`3` hits, `4` installs)** | **`195.8 → 179.6 MiB` (`-16.2 MiB`, `+1.4 MiB` vs T1)** |
| `app.mjs` `POST /json` (`4W`, `c=64`) | `92,415.9 req/s` (`33.4 µs`, `155.8 MiB`) | `80,686.1 req/s` (`38.4 µs`, `195.8 MiB`) | `86,486.0 req/s` (`36.5 µs`, `180.0 MiB`) | **`89,008.7 req/s` (`+10.3%` vs unfiltered, `35.2 µs`)** | **`37 → 10 → 1` (`3` hits, `20` installs)** | **`195.8 → 175.6 MiB` (`-20.2 MiB`)** |
| `app.mjs` `/fixed` (`4W`, `c=64`) | `154,533.6 req/s` (`16.9 µs`, `153.2 MiB`) | `121,745.0 req/s` (`20.4 µs`, `195.8 MiB`) | `150,958.0 req/s` (`17.4 µs`, `170.2 MiB`) | **`150,981.6 req/s` (`+24.0%` vs unfiltered, `17.3 µs`)** | **`37 → 1 → 0` (`0` installs)** | **`195.8 → 168.4 MiB` (`-27.4 MiB`)** |

- **Monolithic `4W --whole-program` (`Variant::Http` + Option 1a, `app.mjs`, `c=128`) & 100-VM Density Sanity:**
  - `offscript vm serve --whole-program app.mjs`: **`26,655.9 req/s`** (`141.0 µs` VM) on `/ssr?category=compute`, **`163,305.5 req/s`** (`15.9 µs` VM) on `POST /json`, and **`272,301.7 req/s`** (`6.8 µs` VM) on `/fixed`.
  - `density_bench 100 4 4`: **`12.2 µs/VM`** amortized `L0+L1` restore, **`22.2 KiB/VM`** idle `PrivDirty` (`0 KiB/VM` guest compiler RSS), **`769,231 req/s`** warm steady-state turns (`p50 = 3 µs`, `p99 = 10 µs`), **`13 µs`** cross-tenant hot-swap `p50`, and `0 / 0 / 0` leaked `/dev/offscript-ring` VMs/pages.

## Cross-Unit Super-Module Tier-2 & 5..8-Argument Wide Call Specialization

In multi-package `Split L0+L1` ES module applications (`vnode` + `ssr` + `app`),
per-unit Tier-2 batching still stopped at package `vmctx` boundaries and at the
4-argument `$fs_scalar_code_table` ABI ceiling (`<= 8` Wasm parameters). Cross-Unit
Super-Module Tier-2 fuses hot functions across multiple dynamically linked ES
modules—and across both `$fs_scalar_code_table` (`0..4` JS args) and
`$fs_wide_code_table` (`5..8` JS args)—into **one** Wasmtime `Instance` (`1`
`vmctx`) so Cranelift (`Inlining::Yes`) inlines directly across ES module package
boundaries.

1. **`$fs_wide_code_table` 12-parameter candidate bodies & arity-4/8 call-ICs (`src/tier2.rs`).**
   - `select_candidates` and `collect_small_callees` scan both `$fs_scalar_code_table`
     (8 Wasm params) and `$fs_wide_code_table` (12 Wasm params, `is_wide = true`,
     sidecar format `FST2TPL2`). Intra-unit direct calls to wide candidates rewrite
     to `call_indirect` / `return_call_indirect $fs_wide_code_table (type
     $fs_wide_signature)` so table swaps activate immediately.
   - `rewrite_tier1_dynamic_calls` and `install_tier1_helpers` extend linear-memory
     `[c0, c1]` call-IC cells to 4-argument `$fs_call_scalar` (`$fs_t1_call_scalar4`)
     and 5..8-argument `$fs_call_wide8` (`$fs_t1_call_wide8`). Both wide/4-arg
     helpers emit a 6-instruction Cranelift-inlinable `[$cell] < 0` fast-bypass
     frontend ahead of `$fs_t1_ic_scalar4` / `$fs_t1_ic_wide8` (plus a non-null
     `$meta` guard and one-shot `-1` miss latching) so non-`PLAIN` / builtin call
     sites (`Preact.h`, `Array.prototype.map`, `Function.prototype.call`) incur zero
     repeated stack-frame spills or dirty linear-memory writes in Tier-1.
   - In Tier-2 (`Specializer::build_call_site_helper`), specialized arity `0..4` and
     arity `8` call sites adapt arguments across narrow (`8`-param) and wide
     (`12`-param) targets automatically (padding missing slots with `ref.null any` or
     forwarding explicit `$count`) and emit direct `return_call $fs_t2_entry_{code}`
     or `return_call $fs_t2_cloned_callee_{code}` across package boundaries.

2. **Multi-unit WAT disambiguation (`$t2u{ord}_*`) & single-`vmctx` fusion (`specialize_super_batch_wasm`).**
   - Unit-private GC/function types (`types[runtime_types_len..]`), owner globals,
     and non-leaf `owner_functions` in participating unit `ord` are alpha-renamed to
     `$t2u{ord}_{bare}` via `rename_wat_function` / `rename_wat_text`, eliminating
     cross-unit WAT symbol collisions while sharing canonical runtime types (`0..runtime_types_len`).
   - Multi-unit Super-Modules import each owner's helpers from its dedicated module
     namespace `"offscript-tier2-owner-{unit_uid:016x}"` (`owner_import_module_for`),
     union all `runtime` imports (`memory`, functions, globals, tables, tags, and
     `non_collecting` GC safepoint metadata), export each specialized entry as
     `"offscript.tier2.code.{code_idx}"`, clone cross-package `SmallCalleeTemplate`s
     (`<= 80` Wasm ops, 8- or 12-param) from any registered unit in the same runtime
     namespace, and emit shared unit-local IC/callback/budget/length leaves once per
     Super-Module.

3. **`REQ_SUB_SUBMIT_SUPER_TIER2`, 2-wave quiescent guest scheduler & dual-table rollback (`crates/unikernel-host/src/dynamic.rs`, `src/unikernel_dynamic.rs`).**
   - `poll_live_tier2` drains all non-empty unit rings into per-unit `hot_set`s and
     schedules up to `MAX_SUPER_BATCH_WAVES = 2` cross-unit harvests per VM lifecycle:
     - **Wave 1 (`tier2_super_waves == 0`):** submits immediately on the first hot
       ring drain (`REQ_SUB_SUBMIT_SUPER_TIER2`, `HOST_OP_DYNAMIC_COMPILE` sub-op `5`,
       uploading `[registered_unit_uids, hot_unit_windows]`).
     - **Wave 2 (`tier2_super_waves == 1`):** waits for full module-graph quiescence
       (`tier2_turns_since_reset >= 72` and `tier2_quiet_turns >= 8`) before
       harvesting late-warming routes/units. `OffscriptDynamicBackend` tracks
       `tier2_installed_super: Option<(i32, Tier2BatchCacheKey)>` (scrubbed on
       `reset_state`) so Wave-2 re-harvests whose profitable selection matches Wave 1
       return `ACTION_TIER2_SKIP` immediately (`0` duplicate `.cwasm` IPC transfers,
       `0` duplicate `W^X` `DynamicCodeBuffer` or `Instance` allocations).
   - Ready super-batches encode 17-byte `[unit_uid: u64, cand_idx: u32, code_idx: u32,
     flags: u8]` descriptors (`bit 0 = depends_on_watch_epoch`, `bit 1 = is_wide`,
     delivered inline via `ACTION_TIER2_READY` or via `REQ_SUB_POLL_TIER2` under the
     `unit_uid == 0` multi-owner sentinel).
   - `install_guest_tier2_super_cwasm` links each `"offscript-tier2-owner-{uid:016x}"`
     import against its live `GuestTier2Unit.instance`, atomically swaps both
     `table/fs_scalar_code_table` and `table/fs_wide_code_table`, and preserves
     `existing.tier1_func` across Wave-2 upgrades so `$fs_watch_epoch` invalidation
     reverts every affected scalar and wide slot directly back to original Tier-1.

4. **Proactive owner-call cost model (`AGENTS.md`: `filter_admissible_split_candidates` & `select_profitable_super_batch`).**
   - `count_owner_calls_with` scans `W::Call`, `W::ReturnCall`, and raw `call` /
     `return_call` tokens for unit-private `owner_functions` (excluding self-contained
     unit-local IC leaves), charging `owner_call_penalty = loop_owner_calls * 6 +
     uniq_owner_callees * 2`.
   - At compile time, `filter_admissible_split_candidates` skips Tier-1 heat rings,
     `call_indirect` rewrites, and call-IC wrappers on `SplitUnit` functions that are
     statically un-admissible (`loop_owner_calls >= 6`, `uniq_owner_callees >= 12`,
     or failing both `max_possible_score >= penalty + 6` and closure bounds),
     keeping monolithic framework dispatchers (`preact-render-to-string`'s
     `_renderToString`, `Hono` router loops, `Zod` schema loops, and `arguments`-using
     `Preact.h`) on unobstructed direct Tier-1 calls.
   - At harvest time, `select_profitable_super_batch` runs a 3-pass `viable_hot_codes`
     fixed point (`+5` cross-unit direct/cloned call, `+4` polymorphic/watched-absence/
     watched-inherited/same-unit small or bimorphic call, `+1` same-unit hot call,
     up to `+2` monomorphic hoist score, minus `owner_call_penalty`) followed by a
     bidirectional cross-unit call-graph closure (`loop_owner_calls == 0`,
     `uniq_owner_callees <= 6`, `out_owner_calls <= 20`). On 3-package ES module SSR
     (`vnode.mjs` + `ssr.mjs` + `app.mjs`), all 3 units fuse into `super_modules = 1`;
     on unmodified 30-unit `app.mjs` (`Hono` + `Preact` + `Zod`, where `Preact.h` uses
     `arguments` and `_renderToString` invokes components through `Function.prototype.call`),
     the cost model cleanly specializes only profitable watched-absence/polymorphic
     units (`super_modules = 0`, `1` background compile) without admitting unprofitable
     cross-`vmctx` wrappers.

### 5. Cross-Unit Super-Module & Wide-Call Bare-Metal `/dev/offscript-ring` A/B Results

3 interleaved paired repetitions (`TIER2=0` vs `TIER2=1`, prewarmed `L0+L1` caches,
serialized under `flock /tmp/offscript-ring-bench.lock`; `4W` verified under single-CCD
`L3#0` isolation on CCD0 with server pinned to physical cores `taskset -c 4-7`, SMT
siblings `20-23` left idle, `http-bench` pinned to physical cores `taskset -c 1-3`,
`1.2 s` warmup + `2.0 s` timed window wrapped by hardware PMU `perf stat -e
instructions:u,cycles:u,task-clock -p <server_pid>`; `0` errors across all trials):

| Case / Workload (`Split L0+L1`) | Workers | Route | Tier-1 `req/s` (`VM µs`) | Live Tier-2 `req/s` (`VM µs`) | Δ `req/s` | `CPU µs/req` (`task-clock`, `T1 → T2`) | `insns/req` (`T1 → T2`) | `super` / `bg` / `hits` / `inst` | Sites (`prop` / `neg` / `hoist` / `call`) | Load PSS (`T1 → T2 MiB`) |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `poly_ssr.js` (5-arg wide `h`) | `1W` (`c=16`) | `/ssr?category=compute` | `29,119.7` (`24.6`) | **`32,909.8` (`20.4`)** | **`+13.0%` (`-17.1%` VM)** | — | **`531,067 → 437,543` (`-93.5K`, `-17.6%`)** | `0 / 1 / 0 / 1` | `11 / 2 / 1 / 1` | `110.3 → 112.7` |
| `poly_ssr.js` (5-arg wide `h`) | `4W` (`c=64`) | `/ssr?category=compute` | `121,438.7` (`25.1`) | **`142,072.5` (`20.7`, peak `142,609`)** | **`+17.0%` (`-17.5%` VM)** | **`32.92 → 28.15` (`-14.5%`)** | **`627,169 → 515,345` (`-111.8K`, `-17.8%`)** | `0 / 1 / 3 / 4` | `11 / 2 / 1 / 1` | `131.0 → 134.7` |
| `poly_ssr.js` (`3`-core client cap*) | `4W` (`c=64`) | `/fixed` | `267,914.2` (`5.1`)* | `264,950.6` (`5.2`)* | `-1.1%` | `14.31 → 14.53` | `77,095 → 76,971` (`-0.2%`) | `0 / 0 / 0 / 0` | `0 / 0 / 0 / 0` | `129.1 → 130.5` |
| **3-ESM `super_esm` (`vnode` + `ssr` + `app`)** | `1W` (`c=16`) | `/ssr` | `17,367.8` (`46.9`) | **`18,828.2` (`42.8`, peak `18,973`)** | **`+8.4%` (`-8.7%` VM)** | — | **`876,051 → 771,767` (`-104.3K`, `-11.9%`)** | **`1 / 1 / 0 / 2`** | **`12 / 3 / 1 / 2`** | `110.2 → 113.3` |
| **3-ESM `super_esm` (`vnode` + `ssr` + `app`)** | `4W` (`c=64`) | `/ssr` | `71,664.2` (`48.2`) | **`86,508.8` (`38.5`, peak `87,381`)** | **`+20.7%` (`-20.1%` VM)** | **`55.77 → 46.23` (`-17.1%`)** | **`1,074,656 → 912,343` (`-162.3K`, `-15.1%`)** | **`1 / 1 / 3 / 8`** | **`12 / 3 / 1 / 2`** | `131.1 → 134.5` |
| 30-Unit `app.mjs` (Hono + Preact + Zod) | `1W` (`c=16`) | `/ssr?category=compute` | `5,283.9` (`177.3`) | **`5,306.6` (`176.5`, peak `5,320`)** | **`+0.4%`** | — | **`2,304,201 → 2,284,168` (`-20.0K`)** | `0 / 1 / 0 / 1` | `8 / 7 / 0 / 0` | **`135.2 → 148.4`** |
| 30-Unit `app.mjs` (Hono + Preact + Zod) | `4W` (`c=64`) | `/ssr?category=compute` | `21,763.2` (`173.6`) | **`21,920.6` (`172.9`, peak `21,940`)** | **`+0.7%`** | **`183.71 → 182.42` (`-0.7%`)** | **`2,722,886 → 2,705,035` (`-17.9K`, `-0.7%`)** | `0 / 1 / 3 / 4` | `8 / 7 / 0 / 0` | `168.4 → 181.4` |
| 30-Unit `app.mjs` (Hono + Preact + Zod) | `4W` (`c=64`) | `POST /json` | `95,235.0` (`32.8`, peak `95,783`) | **`93,293.4` (`33.8`, peak `93,358`)** | `-2.0%` | `41.98 → 42.86` | `406,373 → 406,752` (`+0.1%`) | `0 / 1 / 3 / 4` | `8 / 1 / 2 / 1` | **`155.5 → 172.2`** |
| 30-Unit `app.mjs` (Hono + Preact + Zod) | `4W` (`c=64`) | `/fixed` | `157,279.3` (`17.0`, peak `160,439`) | **`156,256.0` (`17.2`, peak `156,923`)** | `-0.7%` | `25.42 → 25.59` | `255,040 → 256,109` (`+0.4%`) | `0 / 0 / 0 / 0` | `0 / 0 / 0 / 0` | **`154.8 → 167.7`** |

*\*On `poly_ssr.js` `/fixed` (`77.0K insns/req`), keeping `http-bench` strictly inside CCD0 on 3 physical client cores (`taskset -c 1-3`) saturates client loopback generation at `268k req/s` (`~89k req/s/core`), vs `353.6k req/s` (`3.1 µs` VM) when fanned out across 6 client cores (`taskset -c 6-11`).*

- **`4W --whole-program` `app.mjs` (`c=128`, CCD0-isolated `L3#0`) & 100-VM `density_bench 100 4 4` Sanity:**
  - `offscript vm serve --whole-program app.mjs`: **`27,591.3 req/s`** (peak `27,635.8`, `137.7 µs` VM, `144.87 µs` `task-clock` CPU, `2,173,231 insns/req`, `113.5 MiB` PSS) on `/ssr?category=compute`, **`168,671.1 req/s`** (peak `171,476.6`, `16.0 µs` VM, `23.70 µs` CPU, `248,028 insns/req`, `95.4 MiB` PSS) on `POST /json`, and **`252,697.4 req/s`** (peak `258,489.1`, `7.7 µs` VM, `15.73 µs` CPU, `120,548 insns/req`, `93.6 MiB` PSS) on `/fixed`.
  - `OFFSCRIPT_UNIKERNEL_BACKEND=ring density_bench 100 4 4`: **`10.0 µs/VM`** amortized `L0+L1` restore (`1.00 ms` across 100 VMs, `0` idle OS threads), **`22.1 KiB/VM`** idle & post-reclaim `PrivDirty` (`15.8 µs/VM` reclaim, `0 KiB/VM` guest compiler RSS), **`621,118 req/s`** warm steady-state turns (`p50 = 3 µs`, `p99 = 12 µs`), **`14 µs`** zero-`mmap` hot-swap `p50` (`57 µs` swap+req `p50`), and `0 / 0 / 0` `/sys/module/offscript_ring/parameters/{vms,pinned_pages,table_pages}`.

## Validation Summary

- `tier2` (`7/7`) & `unikernel_dynamic::tests` (`8/8`) (`--lib --features unikernel-vm,http`
  on `/dev/offscript-ring`): all passed, including
  `tier2_fuses_cross_unit_super_module_with_wide_calls_and_cross_package_inlining`,
  `unikernel_tier2_super_batch_multi_owner_linker_2wave_quiescence_and_wide_table_swap`,
  `unikernel_live_tier2_cross_unit_super_module_3esm_wide_and_scalar_end_to_end`,
  `tier2_coalesces_multi_candidate_unit_with_direct_sibling_calls_and_local_ic_leaves`,
  `tier2_sidecar_roundtrip_and_bounded_cache_eviction`, `host_live_tier2_*`, and
  `unikernel_live_tier2_*` (verifying 3-ESM Wave-1 + quiescent Wave-2 fusion,
  `$t2u{ord}_*` WAT disambiguation, zero indirect `$fs_wide_code_table` calls across
  fused 5..8-arg targets, Worker-1 `0 ms` cache hits, dual scalar+wide table
  `$fs_watch_epoch` rollback, `reset_to_template` tenant isolation, and 10,000-turn
  bounded memory).
- `tests/js/live-tier2-deopt.js` (`--test js_regressions`, `OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`):
  **`28/28` passed** (covering 0..3-arg, 4-arg `$fs_call_scalar`, and 5..8-arg
  `$fs_call_wide8` / `$fs_wide_code_table` specialization, arity-mismatch calls,
  3rd-callee megamorphic fallback, non-callable `TypeError`, shape reorder, `delete`,
  accessor `get`, mid-call shape mutation, and `Object.prototype` `$fs_watch_epoch`
  deoptimization).
- `crates/unikernel-vmm --lib` (`ring` & `ring-emu`) + `http_binary_streaming` + `unikernel_vm::`:
  **`63/63` + `63/63` + `4/4` + `21/21` passed**.
- `scripts/agent-test262.sh` (`OFFSCRIPT_AGENT_TEST_OPTIMIZED=1` on
  `language/expressions/property-accessors` and `language/expressions/call`, both
  default and `OFFSCRIPT_LIVE_TIER2=1 OFFSCRIPT_TIER2_THRESHOLD=4`): **zero
  regressions** (`42/42` `property-accessors`, `209/213` combined).
