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

## Architecture and Execution Lifecycle

1. **Scoped Tier-1 instrumentation (`tier2::CompileScope`).**
   Server and VM builds enter `CompileScope`, enabling `instrument_split_unit`
   (for `--link runtime` entry units and dynamically loaded ES modules) and
   `instrument_whole_module` (for `--whole-program` and host `offscript serve`).
   One-shot CLI `offscript compile`, `offscript run`, and Test262 runs execute
   outside `CompileScope` and remain byte-identical unless `OFFSCRIPT_LIVE_TIER2=1`
   is explicitly set.
2. **Zero-allocation linear-memory heat ring.**
   Up to `MAX_TIER2_CANDIDATES = 64` scalar bodies (`$fs_scalar_body_*`) per unit
   receive:
   - a 5-instruction entry check against an 8-byte `[count: u32, queued: u32]`
     cell in a unit-local linear-memory control block (`offscript.tier2.ctrl`);
   - 8-byte `[primary_tag: i32, secondary_tag: i32]` call-IC cells on dynamic
     scalar calls (`$fs_call_scalar0..3` / `$fs_unit_callback0..3`); and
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
   - Newly hot ring entries submit their raw 32-byte property-site window and
     8-byte call-IC window to the host via `HOST_OP_DYNAMIC_COMPILE`
     (`REQ_SUB_SUBMIT_TIER2`).
4. **Asynchronous host compilation and cross-worker `.cwasm` caching.**
   `submit_tier2_job` harvests `Tier2Feedback`, computes a canonical SHA-256
   feedback digest, probes `BoundedArtifactCache` (`(profile, unit_uid, cand_idx,
   feedback_digest)`), and on a miss enqueues a non-blocking `BgJob` onto a
   2-thread `offscript-tier2-bg-{0,1}` Cranelift worker pool (`< 2 µs` submission
   time). Subsequent workers that warm the same function with matching shapes hit
   `BoundedArtifactCache` immediately (`ACTION_TIER2_READY`, `0 ms` compile).
   For `--whole-program`, `whole-<tag>.tier2` binary sidecars (`FST2TPL1`) persist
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
- **Recommended next step: Per-unit batched Tier-2 `.cwasm` coalescing + local IC leaves.**
  Coalescing all hot candidates of a unit into a single multi-function Tier-2
  `.cwasm` (rebuilt at most once after a brief quiescence window) and emitting
  unit-local `$fs_unit_read_at` / `$fs_unit_store_at` fast-path leaves inside
  the Tier-2 module will allow Cranelift (`Inlining::Yes`) to inline across
  co-hot sibling functions within one `vmctx` while cutting `tier2_code_bufs` and
  `Instance` metadata by `5–10×`.

## Validation Summary

- `tier2::tests` & `unikernel_dynamic::tests::unikernel_live_tier2_*` (`--lib`
  on `/dev/offscript-ring`): **`3/3` passed**, including all 7 adversarial
  deoptimization invariants (shape reorder, `delete`, accessor `get`, mid-call
  callee shape mutation, 3rd dynamic callee + non-callable `TypeError`,
  `Object.prototype` `$fs_watch_epoch` invalidation + revert), Worker-1 `0 ms`
  `.cwasm` cache hit, `reset_to_template` cross-tenant isolation, sidecar codec
  roundtrip, `BoundedArtifactCache` 16 MiB eviction cap, and `0 B` guest frame
  HWM growth across 10,000 live HTTP turns.
- `tests/js/live-tier2-deopt.js` (`--test js_regressions`): **passed**.
- `crates/unikernel-vmm --lib` (`OFFSCRIPT_UNIKERNEL_BACKEND=ring`): **`63/63`
  passed**.
- `scripts/agent-test262.sh` (`OFFSCRIPT_AGENT_TEST_OPTIMIZED=1` on
  `language/expressions/property-accessors` and `language/expressions/call`, both
  default and `OFFSCRIPT_LIVE_TIER2=1 OFFSCRIPT_TIER2_THRESHOLD=4`): **zero
  regressions** (`42/42` `property-accessors`, `209/213` combined).
