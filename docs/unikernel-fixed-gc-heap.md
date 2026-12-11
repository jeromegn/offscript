# Unikernel fixed GC heap and zero-bias card table

Each Ring-0 unikernel microVM runs exactly one `wasmtime::Store`, so it has one
GC heap and one generational card table for its whole life. The opt-in Wasmtime
tunable `Config::unikernel_fixed_gc_heap(true)` places both at compile-time
constant addresses:

| object | address | page-table slot |
|---|---|---|
| GC heap base (4 GiB index space) | `0x0100_0000_0000` (1 TiB) | `PML4[2]`, PDPT index 0 |
| GC heap 2 GiB pre-guard | `0x00ff_8000_0000 .. 0x0100_0000_0000` | `PML4[1]`, never touched |
| GC heap 2 GiB post-guard | `0x0101_0000_0000 .. 0x0101_8000_0000` | `PML4[2]` |
| card table (`8 MiB + 4 KiB`) | `0x8000_0000` (2 GiB) = `heap_base >> CARD_SHIFT` | `PDPT0[2]`, above Slot 3 |
| bump arena (`wasmtime_mmap_new`) | `0x0102_0000_0000 ..` | `PML4[2..256]` |

With `CARD_SHIFT = 9`, the biased card table that compiled code uses is
`card_table - (heap_base >> 9) = 0x8000_0000 - 0x8000_0000 = 0`. The card of a
GC slot at native address `a` is therefore the byte at `a >> 9`. Every slot
address lies in `[0x0100_0000_0000, 0x0101_0000_0000)`, so its card address lies in
`[0x8000_0000, 0x8080_0000)`.

The default is `false`. Userspace `offscript`, Test262, and every non-unikernel
engine compile exactly as before. The flag is part of the serialized
`Tunables`, so `Module::deserialize` rejects a `.cwasm` whose host precompiler
and guest engine disagree.

## Compiled code

`FuncEnvironment::get_gc_heap_base` / `get_gc_heap` produce
`iconst.i64 0x10000000000` instead of the `vmctx -> store_context -> gc_heap_base`
load chain. `VmctxLoadChain` gained a constant form for `HeapData::base`.
`emit_card_mark` and `emit_card_range_mark` drop the
`vmctx -> gc_heap_data -> card_table_biased` loads and the `iadd`. The
following is a reference store into an old object (`struct.set $next`) in
`crates/unikernel-vmm/tests/fixed_gc_heap.rs`:

```asm
; legacy (base in r12, gc_heap_data in rbx)     ; fixed (base in r15)
lea  rdx, [r12+rcx+0x10]                         lea  rdx, [rcx+r15+0x10]
mov  [r12+rcx+0x10], eax                         mov  [rcx+r15+0x10], eax
mov  rsi, [rbx+0x8]        ; card_table_biased   shr  rdx, 9
shr  rdx, 9                                      mov  byte ptr [rdx], 1
mov  byte ptr [rsi+rdx], 1
```

### Two Cranelift mid-end adjustments

With stock rules, the constant base made code **larger and slower**. The JS
app below grew by +3.78% of function code, and the first A/B measured up to +5%
call cycles. Two rules caused this:

1. `(x + K1) + K2 -> x + (K1 + K2)` reassociation (`opts/cprop.isle`) folded
   the base into every field offset. Each access then needed its own 10-byte
   `movabs r, 0x1000000000c` / `…10` / `…14` instead of
   `[x + base + 0xc]`. The rule now skips the fold when `K1` does not fit a
   sign-extended 32-bit immediate and `K2` does. On x64 that fold can never
   shrink code: `K1` needs a register either way, and `K2` becomes a
   displacement.
2. `iconst` rematerialization in every using block (`opts/remat.isle`)
   repeated the 10-byte `movabs` per block. Constants that no 32-bit
   immediate encodes (sign- or zero-extended) are no longer rematerialized.
   They are elaborated once per dominating scope, hoisted out of loops, and
   kept in a register.

Effect of the two adjustments, measured on the same modules (`.cwasm` code is
the sum of `wasm[..]::function[..]` symbol sizes):

| module | legacy layout | fixed, stock rules | fixed, adjusted rules |
|---|---|---|---|
| ES2025 JS app (`JS_GRAPH_STRESS`, 4,143 functions) | 3,080,347 B → 3,080,443 B (+96 B) | 3,196,891 B (+3.78%) | **3,084,623 B (+0.14%)** |
| Wasm GC card stress (`CARD_STRESS_WAT`) | 1,500 B (unchanged) | 1,607 B (+7.1%) | 1,561 B (+4.1%) |

The adjusted rules move default (legacy-layout) codegen by +96 B
(+0.003%) on the 3 MB JS app. The only filetests with wide `i64` constants
across blocks (`isa/riscv64/issue-12811.clif`, the `issue88xx` set, and
`isa/x64/branches.clif`) produce byte-identical VCode with and without the
change. `isa/x64/{branches,immediates,store-imm}.clif` and
`isa/aarch64/condbr.clif` match their precise expectations. The full
`clif-util test` runner needs `capstone`, which is unavailable offline. A
scratch harness built on `cranelift-reader` + `cranelift-codegen` did these
checks.

The remaining fixed-layout code cost is the materialization itself: a 10-byte
`movabs` versus the legacy two 4-byte loads, about 2.3 per function in the JS
app (9,445 total). Each of its 1,675 two-instruction card marks saves a load
and a SIB byte, which almost cancels this. In the small WAT module, register
allocation spills the `gc_heap_data` pointer once the base occupies `r15`. The
test bounds fixed-layout growth at 1% for the JS app and 8% for the WAT.

## Runtime placement

- `wasmtime_environ::copying::{UNIKERNEL_FIXED_GC_HEAP_BASE,
  UNIKERNEL_FIXED_CARD_TABLE_BASE}` hold the addresses (const-asserted:
  `0x8000_0000`, 4 GiB-aligned base). `MemoryTunables::fixed_base()` returns
  the base for `MemoryKind::GcHeap`.
- `MmapMemory::new` maps the GC heap with `Mmap::accessible_reserved_at(base -
  pre_guard, ...)`. `grow_to` refuses to move it, and `Memory::new_dynamic`
  checks that a custom memory creator honored the base. `Config::validate`
  requires a 64-bit target and a GC heap reservation of at least 4 GiB, so the
  heap never moves, and rejects the pooling allocator.
- `CardTable::new(fixed)` maps the card table at `0x8000_0000`, and
  `resize_space` debug-asserts the zero bias.
- The `sys` backends add `Mmap::new_at`:
  - `custom-virtual-memory`: the embedder's new C ABI
    `wasmtime_mmap_new_at(addr, size, prot) -> i32`.
  - Unix: an `mmap` hint, verified and unmapped on mismatch, never `MAP_FIXED`.
  - Windows: `VirtualAlloc(addr)`.
  - miri: unsupported.
  `Engine::precompile_module` never maps a heap, so host precompilation works
  on any host.

The guest's `vm_traps.rs` splits the lower half:

- `LAZY_VMA_MIN = 0x8000_0000`. `try_demand_commit` and `wasmtime_mprotect` now
  accept `[LAZY_VMA_MIN, VIRT_ARENA_END)`. Everything below is the boot identity
  map (Slots 0-3, `PDPT0[0..2]`).
- `[LAZY_VMA_MIN, VIRT_ARENA_BASE)` is the fixed zone. Only
  `wasmtime_mmap_new_at` hands out addresses there. It requires page alignment
  and containment, and rejects overlap with any live fixed reservation. A
  4-entry `.bss` table tracks reservations, because the VMA table records only
  accessible ranges. `wasmtime_munmap` releases a reservation it fully covers,
  so a dropped and recreated `Store` maps again at the same address.
- `VIRT_ARENA_BASE = 0x0102_0000_0000`, right after the GC heap window and inside
  the same `PML4[2]` entry, so the arena and the GC heap share one PDPT frame.
  With the arena at `PML4[1]`, the fixed layout cost one extra page-table frame
  per VM (native TS: 600 KiB vs 596 KiB). Dynamic `.cwasm` code buffers still
  come from the arena (`>= VIRT_ARENA_BASE`).

### Configuration sites

All four builders set `.unikernel_fixed_gc_heap(true)`:

- the guest `build_engine` (`vm-traps` only; the non-`vm-traps` engine has a
  64 MiB movable heap);
- `offscript_unikernel_vmm::precompile_for_unikernel`;
- `src/unikernel_vm.rs` `precompile_for_unikernel`;
- `src/unikernel_dynamic.rs` `unikernel_precompile_engine`, which covers `eval`,
  `new Function`, ESM `import()`, and tier-up `.cwasm`.

The prewarm cache `CACHE_FORMAT_VERSION` is now 3, so stale L0 caches rebuild.

For A/B measurements, `FLAG_LEGACY_GC_LAYOUT` (`ControlPage::flags`, set
through `RunRequest::extra_flags`) boots the guest engine without the fixed
layout. `precompile_for_unikernel_with_gc_layout(.., false)` compiles a
matching `.cwasm`. Both layouts run on the same ELF.

## Measurements

The host was otherwise quiet (load average ≈ 1). Measurements use the
`test262` profile guest ELF (RX `PT_LOAD` `0x1e3a27`, 0 relocations) and
one-shot VMs. Fixed and legacy runs alternate, and each row gives the median of
its runs. `crates/unikernel-vmm/tests/fixed_gc_heap.rs` prints every number.

| workload | call cycles, fixed vs legacy (one value per test invocation) | dirty Slot 3 | demand `#PF`s |
|---|---|---|---|
| Wasm GC card stress: 200 × 4,096 old→young `struct.set` + `array.copy`, 7 runs/layout | −1.97%, −0.01%, −1.03%, −1.22%, −1.82% | 1,872 KiB both | 402 both |
| ES2025 JS object graph + binary-trees GC stress (2 MiB initial heap), 5 runs/layout | −0.33%, −0.61%, −0.47%, −0.53%, −0.14% | 18,676 KiB both | 4,166 both |
| Native TS `examples/loop.ts`, 3 runs/layout | −0.13%, −2.11% (short run; noisy) | 596 KiB both | 11 both |

- Output parity: every run checks the result in both layouts and on host
  userspace. The WAT returns `1_758_822_400` and verifies every `next`/`peer`
  link and the copied array. The JS prints
  `fixed-gc: 1433400 67100672 8192 34197504`.
- Memory: the fixed layout adds no dirty pages and no page-table frames
  relative to legacy. The native TS dirty footprint is 596 KiB in both layouts.
  The same build with the original arena base (`0x80_0000_0000`) also measures
  596 KiB, so the 588 KiB in `docs/unikernel-aot.md` predates this build.
- Fixed runtime and code costs: one virtual window
  `[0x00ff_8000_0000, 0x0102_0000_0000)`, plus the card table's PD and PT frames
  (2 × 4 KiB) in `PDPT0[2]`. The legacy layout paid the same frames inside the
  arena.

Taken together, the speedup is real but small: about 0.5% on a realistic JS
GC workload and about 1% on a card-mark-bound microbenchmark. Legacy code
already kept `gc_heap_base` in a register with hoisted, `readonly`/`can_move`
loads, so the measurable gains come from the card mark: one load and one
`add` fewer per reference store, with no dependency on `gc_heap_data`.

### Unikernel vs host userspace (observation, not caused by this change)

The same JS script reports `elapsed_ms` of about 264 ms in the guest (2 MiB
initial GC heap) and about 147 ms under `offscript run` on the host. With a
64 MiB initial guest GC heap, the guest takes 245 ms, so heap sizing explains
only ~7% of the gap. The hypothesis that 4 KiB stage-1 pages under nested
paging explain the rest was tested in `docs/unikernel-stage1-hugepages.md`: 2 MiB
stage-1 x 2 MiB stage-2 pages cut the 4,166 demand faults to 78 but the time
by only 4.5% (261 -> 249 ms). A one-off experiment that compiled the guest
`.cwasm` with `compiler_inlining(Inlining::Yes)`, as the host `runtime_config`
does, cut it by 14% (261 -> 224 ms). `docs/unikernel-js-throughput-parity.md`
now applies it by default and accounts for the rest of the gap.

## Validation

Every step below ran with `OFFSCRIPT_AGENT_TEST_OPTIMIZED=1`:

- `--test fixed_gc_heap`: 5 tests. These are the codegen inspection, the
  three KVM A/B parity tests, and a host Linux test. The host test runs a
  fixed-heap `Store`, checks that a second live fixed heap fails with
  "the address range is already in use", and remaps after the first is
  dropped.
- Guest ELF (`test262` profile, optimized and not): 0 relocations, RX
  `PT_LOAD` `0x1e3a27`.
- The `unikernel-vmm` `--lib`, `host_capabilities`, and `wasi_and_apps` suites.
- `--lib -- unikernel_vm::tests` and `--lib -- unikernel_dynamic`.
- `--test js_regressions` (userspace is unchanged: the flag defaults to off).
- Cranelift filetests: see the mid-end rule section above. A scratch
  harness ran them, not `clif-util test`.

`OFFSCRIPT_FIXED_GC_DUMP=DIR` keeps both `.cwasm`s from the codegen test, for
`objdump -d -M intel`.

## Limitations

- Only one fixed GC heap can be live per address space. A second
  `Store::new` GC heap fails cleanly while the first exists.
- On the host (Linux), a fixed-heap `Store` maps at `0x0100_0000_0000` with an
  `mmap` hint. It fails if the address is taken. Use the flag only for
  unikernel engines.
- `Config::unikernel_fixed_gc_heap` requires `gc_heap_reservation >= 4 GiB` and
  64-bit pointers.
