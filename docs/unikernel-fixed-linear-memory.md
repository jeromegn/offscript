# Unikernel fixed primary linear memory and whole-program `vm serve`

Under `/dev/offscript-ring` (and KVM), every worker microVM runs inside its own
hardware `CR3` and owns the entire 128 TiB lower canonical virtual address
space (`PML4[0..255]`), unlike Linux userspace (`offscript serve`) where 4–32
worker `Store`s share a single process `CR3`.

This extends the constant-address unikernel layout (`docs/unikernel-fixed-gc-heap.md`)
with two capabilities:

1. **`Config::unikernel_fixed_linear_memory(true)` (`0x0000_0200_0000_0000`)**:
   maps the primary 32-bit static linear memory (`memory 0`, 4 GiB reservation +
   pre/post hardware guards) at a compile-time constant address so Cranelift
   materializes `movabs r64, 0x20000000000` instead of loading
   `VMMemoryDefinition.base` from `vmctx` (1 load for defined memory 0, 2 serial
   loads for imported memory 0 in split units).
2. **`offscript vm serve --whole-program`**: compiles a dedicated single-tenant
   app (single-file `.js`/`.ts --mode js` or ES module graph `.mjs` with
   `node_modules` packages) together with the Offscript runtime and statically
   linked engines into one whole-program `.cwasm` (`Inlining::Yes`, fixed GC
   heap, fixed primary linear memory) in Slot 1 (`SLOT1_MAX_LEN = 256 MiB`),
   booting directly to `L1` (`HC_READY_FOR_REQUEST`) and caching both `.cwasm`
   and zstd `L1` snapshot in `--cache-dir`.

## Address-space layout

| object | virtual address | page-table slot |
|---|---|---|
| Boot identity map (Slots 0–3) | `0x0000_0000 .. 0x8000_0000` | `PDPT0[0..2]` |
| Generational GC card table (`8 MiB + 4 KiB`) | `0x8000_0000` | `PDPT0[2]` |
| PCIe MMIO window (`FLAG_RING0_NVME`/`NET`) | `0xc000_0000 .. 0x1_0000_0000` | `PDPT0[3]` |
| Fixed GC heap (`4 GiB` + `2 GiB` pre/post guards) | `0x0100_0000_0000` (1 TiB) | `PML4[2]` |
| Fixed primary linear memory (`memory 0`, `4 GiB` + guards) | `0x0200_0000_0000` (2 TiB) | `PML4[4]` |
| Dynamic bump arena (`wasmtime_mmap_new`) | `0x0202_0000_0000 .. 0x8000_0000_0000` | `PML4[4..256]` |

`VIRT_ARENA_BASE` in `crates/unikernel/src/vm_traps.rs` moves to
`0x0000_0202_0000_0000` so the fixed zone `[LAZY_VMA_MIN, VIRT_ARENA_BASE)`
contains the card table, fixed GC heap, and fixed primary linear memory while
sharing `PML4[4]`'s PDPT frame with dynamic bump allocations. Because
`0x0200_0000_0000 >= STAGE1_2M_MIN`, primary linear memory also participates in
2 MiB stage-1 hugepage promotion once grown past 2 MiB.

## Multi-module safety (auxiliary engines & self-hosted compiler)

A unikernel `Store` can instantiate auxiliary lazy engine modules
(`regex_engine.cwasm`, `normalizer.cwasm`, `temporal.cwasm`, `intl.cwasm`, each
importing `memory 1..4` from `runtime.cwasm`) or a separate `Store` hosting the
self-hosted `compiler.cwasm` (which defines its own `memory 0`). Three invariants
keep multi-module execution safe:

1. **Per-module tunable (`Module::unikernel_fixed_linear_memory`)**: serialized
   into the compiled `Module` metadata. Auxiliary engines and `compiler.cwasm`
   are precompiled via `precompile_aux_for_unikernel` with
   `unikernel_fixed_linear_memory(false)`.
2. **One-way deserialization check (`serialization.rs`)**: an engine with
   `unikernel_fixed_linear_memory = true` accepts modules compiled with either
   `true` or `false`; an engine with `false` rejects modules compiled with `true`.
3. **Runtime placement & import verification**:
   - `OnDemandInstanceAllocator::allocate_memory` requests
     `UNIKERNEL_FIXED_LINEAR_MEMORY_BASE` only when `MemoryKind::LinearMemory`,
     `memory_index == 0`, `module.unikernel_fixed_linear_memory`,
     `module.num_imported_memories == 0`, and `is_unikernel_fixed_linear_memory`
     (32-bit, non-shared, non-moving `memory 0`). Auxiliary memories (`memory 1..`)
     and `fixed_linear_memory = false` modules allocate dynamically from
     `wasmtime_mmap_new`.
   - `InstanceAllocator::allocate_module` verifies that any module compiled with
     `unikernel_fixed_linear_memory = true` and importing `memory 0` (split
     `--link runtime` units) receives a `VMMemoryDefinition` whose `base` is
     exactly `0x0200_0000_0000`.
   - `FLAG_LEGACY_LINEAR_MEMORY` (`1 << 13` in `ControlPage::flags`) boots the
     guest `Engine` with `unikernel_fixed_linear_memory(false)` for A/B testing
     on the same guest ELF.

## Codegen & `VMContext` hot-field audit

For `memory 0` accesses (`make_heap_base_bound`), Cranelift emits
`VmctxLoadChain::constant(I64, 0x20000000000)` for both defined `memory 0` and
imported `memory 0`. The existing Cranelift mid-end guards from fixed GC heap
(`opts/cprop.isle` wide-constant reassociation skip + `opts/remat.isle` no
per-block wide-constant rematerialization) apply automatically:

- **WAT linear memory stress** (`LINEAR_MEM_STRESS_WAT`): `245 B` vs `230 B`
  (`+15 B`), `2` `movabs 0x20000000000` immediates, zero `vmctx` loads in `mix`.
- **ES2025 JS whole-module (`JS_GRAPH_STRESS`)**: `4,836,454 B` vs `4,834,289 B`
  (`+2,165 B`, **`+0.04%`**), `604` `movabs 0x20000000000` immediates, `0` in
  legacy.
- **Split `--link runtime` unit (imported `memory 0`)**: `62,320 B` vs `61,257 B`
  (`+1,063 B`), `3` `movabs 0x20000000000` immediates replacing 2-load
  `vmctx -> imported_memories[0].from -> base` pointer chases.

### `VMContext` / `Store` hot-field audit under whole-program mode

- **Wasm globals (`get_global_location`)**: in split `unit.cwasm`, every global
  access performs a 2-load chase (`vmctx -> imported_globals[i].from -> value`).
  Whole-program mode converts every Wasm global into a defined global inlined in
  `vmctx` (single `[rdi + disp32]` access).
- **Function tables (`make_table_base_bound`)**: whole-program mode converts
  imported tables into defined tables inlined in `vmctx` (1 load instead of 2)
  and replaces cross-module `VMFuncRef` indirect calls with direct calls eligible
  for Cranelift `Inlining::Yes`.
- **Remaining hot `Store` fields (`VMCopyingHeapData`, `VMStoreContext::stack_limit`)**:
  both are loaded via 4-byte `[vmctx + disp8]` instructions and hoisted per
  function. Replacing them with 10-byte 64-bit `movabs` immediates would grow
  `.text` without reducing register pressure; only a fixed 32-bit sign-extended
  address below `0x8000_0000` (allowing RIP-less `[disp32]` addressing without a
  base register) could improve further, left as future work.

## Whole-program `offscript vm serve --whole-program`

- Single-file `.js`/`.ts --mode js` scripts compile via
  `offscript::compile_whole_vm_script`; ES module graphs (including `node_modules`
  packages like `hono`, `zod`, `preact`, `preact-render-to-string`) compile via
  `module_bundle::compile_whole_vm_module`.
- Only the 9 `func/fs_*` bridge functions required by `JsRequestBridge` and
  timers are exported (`export_vm_bridge_functions`), leaving all remaining app
  and runtime functions internal for pruning and cross-boundary Cranelift
  inlining. The 7 pure string/buffer conversion exports are excluded from
  `call_protocol::host_entry` so they are not wrapped in exception landing pads.
- `WarmVm::capture_l1_direct` boots the self-contained Slot 1 `.cwasm` directly
  to `HC_READY_FOR_REQUEST` (no `L0` runtime or lazy engines in Slot 0) and
  captures a standalone `L1` snapshot layer cached under `--cache-dir` as
  `whole-<tag>.{cwasm,l1.snap,meta.json}`.
- **2 MiB Slot 1 hugepages for large `.cwasm` images**: `WarmVm::slot1_mapping`
  and `run_cwasm_once` allocate 2 MiB-aligned `MADV_HUGEPAGE` backing when
  `cwasm_len >= 2 MiB`, and `set_slot1_executable` promotes full 2 MiB-aligned
  interior `.text` windows directly to `PTE_PS` RX PDEs instead of splitting
  them into 4 KiB PTEs (matching Slot 0's iTLB reach for 25 MiB whole-program
  `.cwasm` images while keeping small units `< 2 MiB` 4 KiB-backed).
- `serve_request_loop` calls `ring::rearm_after_wake()` once after
  `HC_READY_FOR_REQUEST` so workers restored directly from an `L1` snapshot arm
  their per-VM CPL3 Ring fault handler cleanly; `spsc_arm` preserves
  `self.vm.control_flags()`.

## Bare-metal Ring v3 A/B measurements

All timed benchmarks ran serialized under `flock /tmp/offscript-ring-bench.lock`
with server/VM pinned to `taskset -c 8-11` and client to `taskset -c 24-27`.

### 1. `JS_GRAPH_STRESS` (7 rounds, medians, `OFFSCRIPT_UNIKERNEL_BACKEND=ring`)

| Arm | Median script (ms) | Range (ms) | Median `call_cycles` | vs host 16 MiB |
|---|---:|---:|---:|---:|
| Ring split `L0` + unit (2 MiB) | 169.0 | 169–174 | 761,956,290 | +14.19% |
| Ring whole-program, legacy linear mem (2 MiB) | 172.0 | 170–176 | 774,481,815 | +16.22% |
| Ring whole-program + fixed linear mem (2 MiB) | 170.0 | 169–171 | 766,797,435 | +14.86% |
| Ring split `L0` + unit (16 MiB) | 149.0 | 148–154 | 672,392,610 | +0.68% |
| Ring whole-program, legacy linear mem (16 MiB) | 141.0 | 140–142 | 636,187,140 | −4.73% |
| **Ring whole-program + fixed linear mem (16 MiB)** | **140.0** | **139–143** | **630,894,555** | **−5.41%** |
| Host `offscript run --gc-heap-mib 2` | 164.0 | 163–167 | — | +10.81% |
| Host `offscript run --gc-heap-mib 16` | 148.0 | 147–161 | — | 0.00% |

Constant linear memory (`0x0200_0000_0000`) alone saves **−0.83% cycles** at
16 MiB (`630.9M` vs `636.2M`) and **−0.99% cycles** at 2 MiB (`766.8M` vs
`774.5M`); combined with whole-program inlining, Ring v3 beats host
`offscript run` by **−5.41%** (`140 ms` vs `148 ms`) and Ring split `L0` by
**−6.17% cycles** (`630.9M` vs `672.4M`).

### 2. 4-worker Hono+Preact (`/tmp/lane-c-hono-bench/app.mjs`, 3 × 4s medians, 4 × `http-bench` c=16 = 64 conc)

| Arm | `/ssr?category=compute` (req/s) | `/json` (req/s) | `/fixed` (req/s) | Warm startup | `L1` pages | RSS / PSS (MiB) |
|---|---:|---:|---:|---:|---:|---:|
| Ring split `L0` | 15,888.2 (`p50 3.75 ms`) | 58,171.2 (`p50 1.05 ms`) | 87,739.7 (`p50 0.71 ms`) | 1,868.7 ms | 3,298 | 149.2 / 147.0 |
| Ring whole-program, legacy linear mem | 16,597.7 (+4.5%) | 59,586.1 (+2.4%) | 85,107.6 (−3.0%) | 66.8 ms | 1,113 | 88.0 / 86.0 |
| **Ring whole-program + fixed linear mem** | **16,616.6 (+4.6%)** | **60,773.3 (+4.5%)** | **87,971.5 (+0.3%)** | **66.7 ms (28×)** | **1,113 (−66%)** | **88.3 / 86.3 (−41%)** |
| Host `offscript serve` (same machine/client) | 17,962.0 (`p50 3.79 ms`) | 77,919.2 (`p50 0.83 ms`) | 129,713.1 (`p50 0.49 ms`) | — | — | 118.6 / 114.5 |

- **Throughput**: `--whole-program` + fixed linear memory (`0x0200_0000_0000`) +
  2 MiB Slot 1 hugepages gains **+4.6%** on `/ssr?category=compute` (within
  **−7.5%** of host `offscript serve`, with lower `p50` latency `3.67 ms` vs
  host `3.79 ms`), **+4.5%** on `/json` (`+2.0%` from constant linear memory
  alone over whole-program legacy), and **+0.3%** on `/fixed` (`+3.4%` over
  whole-program legacy). The remaining gap to host `offscript serve` on
  `/json` and `/fixed` is dominated by `VM_HTTP_EPILOGUE` text request/response
  framing over `JsRequestBridge` vs host `offscript serve`'s direct binary HTTP
  host ABI (`src/http/web.js`).
- **Memory & startup**: whole-program mode eliminates dynamic `$init` unit
  compilation in Slot 3, cutting `L1` pages by **66.3%** (`3,298 -> 1,113`),
  4-worker resident PSS by **41.3%** vs split `L0` (`147.0 -> 86.3 MiB`) and
  **24.6%** vs host `offscript serve` (`114.5 -> 86.3 MiB`), and warm server
  startup by **28×** (`1,868.7 ms -> 66.7 ms`).
